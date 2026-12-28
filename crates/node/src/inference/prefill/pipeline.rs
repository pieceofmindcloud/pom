use super::*;

#[allow(clippy::too_many_arguments)]
pub async fn run_with_options(
    plan: &PipelinePlan,
    model: &str,
    session_id: &str,
    prompt: &str,
    images: &[Vec<u8>],
    chat_template: bool,
    thinking_enabled: bool,
    chunk_size: u32,
    dtype: WireDtype,
    http: &crate::peer_client::PeerClients,
    routes: &crate::route::RouteTable,
    direct: Option<&crate::direct::DirectReply>,
    tunnel: Option<&TunnelOutboundSender>,
    cancellation: &Cancellation,
    reuse_prefix: bool,
    max_inflight_chunks: usize,
    // `Some` describes a resume point that the caller knows to be safe.
    // The gateway does not use it for an ambiguous transport reply: in those
    // cases it recreates the session cold from chunk 0. Only hub and direct
    // reply know how to resume; the ring ignores it and runs from the start.
    resume: Option<PrefillResumable>,
    trace_id: Option<&str>,
    // Labels of a typed decision; the last peer returns `probe_result`.
    probe: Option<&DecisionProbe>,
) -> Result<PrefillOutcome> {
    check_cancelled(cancellation)?;
    plan.validate_wire_dtype(dtype)?;
    let chunk_size = chunk_size.max(1);
    let n_peers = plan.steps.len();
    let overlap_window = PrefillOverlapWindow::new(max_inflight_chunks);
    if n_peers == 0 {
        return Err(anyhow!("pipeline without peers"));
    }
    if let Some(direct) = direct.filter(|_| plan.supports_direct_reply()) {
        return run_direct(
            plan,
            model,
            session_id,
            prompt,
            images,
            chat_template,
            thinking_enabled,
            chunk_size,
            dtype,
            http,
            routes,
            direct,
            tunnel,
            cancellation,
            reuse_prefix,
            overlap_window.clone(),
            resume,
            trace_id,
            probe,
        )
        .await;
    }
    if plan.supports_relay_chain() {
        return run_ring(
            plan,
            model,
            session_id,
            prompt,
            images,
            chat_template,
            thinking_enabled,
            chunk_size,
            dtype,
            http,
            routes,
            tunnel,
            cancellation,
            reuse_prefix,
            overlap_window.clone(),
            resume,
            trace_id,
            probe,
        )
        .await;
    }

    let started = Instant::now();
    let mut trace = resume
        .as_ref()
        .and_then(|resume| resume.trace.as_deref())
        .cloned()
        .unwrap_or_else(|| {
            trace_id
                .map(|id| RequestTrace::from_plan_with_trace_id(id, model, plan))
                .unwrap_or_else(|| RequestTrace::from_plan(model, plan))
        });
    let window = overlap_window.max_inflight_chunks();
    trace.prefill_overlap_enabled = window > 1 && n_peers > 1;
    trace.prefill_max_inflight_chunks = window as u32;
    // Explicit resume: the loop starts from this chunk/position instead of zero, and
    // the totals of chunk 0 (which will not be seen again) come from the given point.
    let first_chunk = resume.as_ref().map(|r| r.from_chunk).unwrap_or(0);
    let first_start_pos = resume.as_ref().map(|r| r.start_pos);
    let resume_cached_tokens = resume.as_ref().map(|r| r.cached_tokens).unwrap_or(0);

    // A chunk on its way down the chain: the head's reply (with the hidden state)
    // plus the window's permit, which holds the slot until this chunk's
    // downstream finishes. It is `_permit` that bounds depth and memory.
    struct HeadChunk {
        chunk_index: u32,
        meta: serde_json::Value,
        tensor: Option<(Vec<f32>, TensorShape)>,
        head_trace: RequestTrace,
        is_final: bool,
        start_pos: u32,
        stable_len: Option<u64>,
        head_reused: bool,
        prompt_tokens: u32,
        cached_tokens: u32,
        _permit: OwnedSemaphorePermit,
        _byte_permit: OwnedSemaphorePermit,
    }

    enum HeadPumpMessage {
        Chunk(HeadChunk),
        Failure(anyhow::Error),
    }

    let (tx, mut rx) = tokio::sync::mpsc::channel::<HeadPumpMessage>(window.max(1));

    // Head pump: dispatches the chunks serially - each one is a network leg
    // + the head's decode - and hands each one's hidden state to the downstream
    // pump. `next_pos` always comes from the previous chunk's reply,
    // never from the index (see `observed_prefill_start`).
    let head_pump = async {
        let mut idx: u32 = first_chunk;
        let mut start_pos: Option<u32> = first_start_pos;
        // Last confirmed totals, for the resume point when the call
        // to the head of a later chunk fails.
        let mut last_prompt_tokens: u32 = resume.as_ref().map(|r| r.prompt_tokens).unwrap_or(0);
        let mut last_cached_tokens: u32 = resume_cached_tokens;
        loop {
            check_cancelled(cancellation)?;
            let permit = overlap_window.acquire().await?;
            let head_meta = head_prefill_meta(
                session_id,
                idx,
                chunk_size,
                n_peers == 1,
                (idx == 0).then_some(prompt),
                chat_template,
                thinking_enabled,
                reuse_prefix && idx == 0,
                start_pos,
                trace_id,
            );
            let head_meta = add_images_to_head_meta(head_meta, (idx == 0).then_some(images));
            let head_meta = add_probe_to_head_meta(head_meta, probe);
            let mut head_trace = trace_id
                .map(|id| RequestTrace::from_plan_with_trace_id(id, model, plan))
                .unwrap_or_else(|| RequestTrace::from_plan(model, plan));
            let (meta, tensor) = match send_chunk(
                http,
                routes,
                &plan.steps[0],
                tunnel,
                &head_meta,
                None,
                dtype,
                dtype.frame_encoding(),
                idx,
                &mut head_trace,
                0,
                Phase::Prefill,
                cancellation,
            )
            .await
            {
                Ok(v) => v,
                Err(e) if idx == 0 || is_cancelled(&e) => return Err(e),
                Err(e) if crate::relay::is_pre_delivery_error(&e) => {
                    let failure = e.context(PrefillResumable {
                        from_chunk: idx,
                        start_pos: start_pos.unwrap_or(0),
                        prompt_tokens: last_prompt_tokens,
                        cached_tokens: last_cached_tokens,
                        prefill_sequence_id: None,
                        trace: None,
                    });
                    let _ = tx.send(HeadPumpMessage::Failure(failure)).await;
                    return Ok::<(), anyhow::Error>(());
                }
                Err(e) => {
                    let failure = if crate::relay::is_unknown_session_error(&e) {
                        e
                    } else {
                        e.context(PrefillRebuildRequired {
                            from_chunk: idx,
                            start_pos: start_pos.unwrap_or(0),
                            reason: "the head response is ambiguous and the KV may have advanced",
                        })
                    };
                    let _ = tx.send(HeadPumpMessage::Failure(failure)).await;
                    return Ok::<(), anyhow::Error>(());
                }
            };

            let prompt_tokens = meta
                .get("n_prompt_tokens")
                .and_then(|v| v.as_u64())
                .map(|n| n as u32)
                .unwrap_or(last_prompt_tokens);
            let (head_reused, cached_tokens) = if idx == 0 {
                (
                    head_reused_prefix(&meta, reuse_prefix),
                    cached_tokens_of(&meta),
                )
            } else {
                (false, last_cached_tokens)
            };
            last_prompt_tokens = prompt_tokens;
            last_cached_tokens = cached_tokens;
            let more = meta
                .get("more_chunks")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let is_final = !more;
            let chunk_start_pos = match observed_prefill_start(&meta, idx, head_reused) {
                Ok(position) => position,
                Err(error) => {
                    let failure = error.context(PrefillRebuildRequired {
                        from_chunk: idx,
                        start_pos: start_pos.unwrap_or(0),
                        reason: "the head response did not report a reliable absolute position",
                    });
                    let _ = tx.send(HeadPumpMessage::Failure(failure)).await;
                    return Ok::<(), anyhow::Error>(());
                }
            };
            let chunk_next_pos = if more {
                match required_prefill_position(&meta, "next_pos", idx) {
                    Ok(position) => position,
                    Err(error) => {
                        let failure = error.context(PrefillRebuildRequired {
                            from_chunk: idx,
                            start_pos: chunk_start_pos,
                            reason: "the head response did not report the next KV position",
                        });
                        let _ = tx.send(HeadPumpMessage::Failure(failure)).await;
                        return Ok::<(), anyhow::Error>(());
                    }
                }
            } else {
                chunk_start_pos
            };
            let stable_len = meta.get("stable_len").and_then(|value| value.as_u64());
            // Bytes of hidden state that this chunk will hold in RAM until its
            // downstream finishes - `f32` in memory, not the wire's f16.
            let tensor_bytes = tensor
                .as_ref()
                .map(|(values, _shape)| values.len() * std::mem::size_of::<f32>())
                .unwrap_or(0);
            let byte_permit = overlap_window.reserve_bytes(tensor_bytes).await;

            if tx
                .send(HeadPumpMessage::Chunk(HeadChunk {
                    chunk_index: idx,
                    meta,
                    tensor,
                    head_trace,
                    is_final,
                    start_pos: chunk_start_pos,
                    stable_len,
                    head_reused,
                    prompt_tokens,
                    cached_tokens,
                    _permit: permit,
                    _byte_permit: byte_permit,
                }))
                .await
                .is_err()
            {
                break;
            }
            if is_final {
                break;
            }
            start_pos = Some(chunk_next_pos);
            idx += 1;
        }
        Ok::<(), anyhow::Error>(())
    };

    // Downstream pump: carries each hidden state through the remaining hops, up to
    // `window` chunks at a time, and collects the results in send order
    // (`FuturesOrdered`). The final chunk is the one that produces the token and the result.
    let drain = async {
        let mut inflight = FuturesOrdered::new();
        let mut head_closed = false;
        let mut head_failure: Option<anyhow::Error> = None;
        let mut prompt_tokens: u32 = 0;
        let mut cached_tokens: u32 = resume_cached_tokens;
        // Starts at the first chunk this drain carries (a resume starts past 0).
        let mut order: Option<std::sync::Arc<HubChunkOrder>> = None;
        loop {
            check_cancelled(cancellation)?;
            tokio::select! {
                biased;
                maybe = rx.recv(), if !head_closed && inflight.len() < window => {
                    let Some(message) = maybe else {
                        head_closed = true;
                        continue;
                    };
                    let hc = match message {
                        HeadPumpMessage::Chunk(hc) => hc,
                        HeadPumpMessage::Failure(error) => {
                            head_failure = Some(error);
                            head_closed = true;
                            continue;
                        }
                    };
                    prompt_tokens = hc.prompt_tokens;
                    if hc.chunk_index == 0 {
                        cached_tokens = hc.cached_tokens;
                        trace.record_prefix_decision(&hc.meta, reuse_prefix);
                    }
                    trace.merge(&hc.head_trace);
                    let ci = hc.chunk_index;
                    let is_final = hc.is_final;
                    let chunk_start_pos = hc.start_pos;
                    let order = order
                        .get_or_insert_with(|| {
                            std::sync::Arc::new(HubChunkOrder::new(plan.steps.len(), ci))
                        })
                        .clone();
                    inflight.push_back(async move {
                        // Holds the slot and the bytes of this chunk until its forward
                        // finishes - it is what frees the next entry.
                        let _permit = hc._permit;
                        let _byte_permit = hc._byte_permit;
                        let r = forward_hub_chunk(
                            plan,
                            &order,
                            session_id,
                            ci,
                            chunk_size,
                            hc.head_reused,
                            is_final,
                            hc.start_pos,
                            hc.stable_len,
                            hc.meta,
                            hc.tensor,
                            dtype,
                            http,
                            routes,
                            tunnel,
                            cancellation,
                        )
                        .await;
                        (ci, is_final, chunk_start_pos, r)
                    });
                    let depth = inflight.len() as u32;
                    trace.prefill_pipeline_depth_max =
                        trace.prefill_pipeline_depth_max.max(depth);
                    if depth > 1 {
                        trace.prefill_overlapped_chunks += 1;
                    }
                }
                Some((ci, is_final, chunk_start_pos, r)) = inflight.next(), if !inflight.is_empty() => {
                    let (meta, _tensor, downstream_trace) = match r {
                        Ok(v) => v,
                        // Session lost on the peer: the KV to resume from no longer
                        // exists, so it goes straight to the cold rebuild.
                        Err(e)
                            if is_cancelled(&e)
                                || crate::relay::is_unknown_session_error(&e) =>
                        {
                            return Err(e)
                        }
                        // The head has already accepted this chunk. A failure on any
                        // downstream peer may have advanced the KV and does not authorize
                        // repeating the position without rebuilding the session.
                        Err(e) if ci > 0 => {
                            return Err(e.context(PrefillRebuildRequired {
                                from_chunk: ci,
                                start_pos: chunk_start_pos,
                                reason: "downstream failure after the head accepted the chunk; the KV may have advanced",
                            }));
                        }
                        Err(e) => return Err(e),
                    };
                    trace.merge(&downstream_trace);
                    if is_final {
                        return Ok::<_, anyhow::Error>((meta, ci + 1, prompt_tokens, cached_tokens));
                    }
                }
                else => {
                    if let Some(error) = head_failure.take() {
                        return Err(resume_with_trace(error, &trace, started.elapsed()));
                    }
                    return Err(anyhow!("prefill pipeline closed without the final chunk"));
                }
            }
        }
    };

    let (_, (final_meta, chunks, prompt_tokens, cached_tokens)) =
        tokio::try_join!(head_pump, drain)?;

    let token_id = final_meta
        .get("token_id")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| anyhow!("last peer returned no token at the end of the prompt"))?
        as u32;
    info!("prompt ingested in {chunks} chunk(s) of {chunk_size} tokens ({prompt_tokens} tokens)");
    Ok(PrefillOutcome {
        token_id,
        probe: final_meta.get("probe_result").cloned(),
        text: final_meta
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        done: final_meta
            .get("done")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        prompt_tokens,
        retained_tokens: retained_tokens_of(&final_meta, prompt_tokens),
        cached_tokens,
        chunks,
        trace: {
            trace.finish_prompt(prompt_tokens, cached_tokens);
            trace.prefill_ms = trace
                .prefill_ms
                .saturating_add(started.elapsed().as_millis() as u64);
            trace
        },
    })
}

#[allow(clippy::too_many_arguments)]
/// The order of the chunks at each hop after the head in a hub prefill.
/// Several chunks are in flight at once and each walks the hops on its own, so
/// a later chunk could reach a hop before an earlier one - a chunk held up on
/// the way, by the scheduler or the network - and the hop refuses it ("chunk
/// out of order"), which cost the request a cold rebuild and then the request
/// itself. A hop takes a chunk only once the one before it has been answered
/// there; different hops still work on different chunks at the same time.
pub(super) struct HubChunkOrder {
    /// Per step of the plan: the next chunk that hop may take.
    next: Vec<tokio::sync::watch::Sender<u32>>,
}

impl HubChunkOrder {
    pub(super) fn new(steps: usize, first_chunk: u32) -> Self {
        Self {
            next: (0..steps)
                .map(|_| tokio::sync::watch::Sender::new(first_chunk))
                .collect(),
        }
    }

    async fn wait_turn(&self, step: usize, chunk: u32) {
        let mut turn = self.next[step].subscribe();
        // The sender lives as long as `self`, so the wait ends only on the turn.
        let _ = turn.wait_for(|next| *next >= chunk).await;
    }

    /// The chunk is done at `steps`: the next one may go there.
    fn release(&self, steps: std::ops::Range<usize>, chunk: u32) {
        for step in steps {
            self.next[step].send_modify(|next| *next = (*next).max(chunk + 1));
        }
    }
}

/// Frees, when dropped, the hops from `from` on that a chunk will not reach.
struct Unreached<'a> {
    order: &'a HubChunkOrder,
    chunk: u32,
    from: usize,
}

impl Drop for Unreached<'_> {
    fn drop(&mut self) {
        let steps = self.order.next.len();
        self.order.release(self.from.min(steps)..steps, self.chunk);
    }
}

pub(super) async fn forward_hub_chunk(
    plan: &PipelinePlan,
    order: &HubChunkOrder,
    session_id: &str,
    chunk_index: u32,
    chunk_size: u32,
    head_reused: bool,
    is_final_chunk: bool,
    chunk_start_pos: u32,
    chunk_stable_len: Option<u64>,
    mut meta: serde_json::Value,
    mut tensor: Option<(Vec<f32>, TensorShape)>,
    dtype: WireDtype,
    http: &crate::peer_client::PeerClients,
    routes: &crate::route::RouteTable,
    tunnel: Option<&TunnelOutboundSender>,
    cancellation: &Cancellation,
) -> Result<(
    serde_json::Value,
    Option<(Vec<f32>, TensorShape)>,
    RequestTrace,
)> {
    let mut trace = meta
        .get("trace_id")
        .and_then(|value| value.as_str())
        .map(|id| RequestTrace::from_plan_with_trace_id(id, "prefill", plan))
        .unwrap_or_else(|| RequestTrace::from_plan("prefill", plan));
    // Whatever way this chunk leaves - an error, a cancellation - the hops it
    // did not reach are freed for the next chunk.
    let mut unreached = Unreached {
        order,
        chunk: chunk_index,
        from: 1,
    };
    for (i, step) in plan.steps.iter().enumerate().skip(1) {
        check_cancelled(cancellation)?;
        let is_last = i == plan.steps.len() - 1;
        let Some((values, shape)) = tensor.take() else {
            return Err(anyhow!(
                "peer {} returned no hidden state at chunk {chunk_index}",
                plan.steps[i - 1].node_id
            ));
        };
        let mut body_meta = json!({
            "session_id": session_id,
            "pipeline_session": true,
            "chunk_index": chunk_index,
            "chunk_size": chunk_size,
            "is_last": is_last,
            "is_final_chunk": is_final_chunk,
            "reuse_prefix": head_reused,
            "start_pos": chunk_start_pos,
            "scale": 1.0,
        });
        if let Some(stable) = chunk_stable_len {
            body_meta["stable_len"] = json!(stable);
        }
        if let Some(tokens) = meta.get("tokens") {
            body_meta["tokens"] = tokens.clone();
        }
        copy_mrope_positions(&meta, &mut body_meta);
        if let Some(prefix_match_tokens) = meta.get("prefix_match_tokens") {
            body_meta["prefix_match_tokens"] = prefix_match_tokens.clone();
        }
        if let Some(trace_id) = meta.get("trace_id") {
            body_meta["trace_id"] = trace_id.clone();
        }
        order.wait_turn(i, chunk_index).await;
        let sent = send_chunk(
            http,
            routes,
            step,
            tunnel,
            &body_meta,
            Some((&values, shape)),
            dtype,
            step.frame_encoding(),
            chunk_index,
            &mut trace,
            i,
            Phase::Prefill,
            cancellation,
        )
        .await;
        // On an error the guard frees this hop and the ones after it.
        let (next_meta, next_tensor) = sent?;
        order.release(i..i + 1, chunk_index);
        unreached.from = i + 1;
        meta = next_meta;
        tensor = next_tensor;
    }
    Ok((meta, tensor, trace))
}

/// Keeps the physical cells and their logical M-RoPE positions together when
/// a hub forwards a hidden-state chunk to the next slice.
pub(super) fn copy_mrope_positions(meta: &serde_json::Value, body_meta: &mut serde_json::Value) {
    if let Some(positions) = meta.get("mrope_positions") {
        body_meta["mrope_positions"] = positions.clone();
    }
}

/// Same chunk-by-chunk loop as `run`, but each chunk makes exactly one
/// outbound call — to the head — instead of one call per hop. The head
/// relays to its own next hop, which relays to its own, and so on; the
/// eventual answer (and, for the head, its authoritative `more_chunks`/
/// `n_prompt_tokens` — see the overlay fix in `infer_server.rs`'s
/// `handle_prefill`) bubbles back through that same chain of calls.
#[allow(clippy::too_many_arguments)]
pub(super) async fn run_ring(
    plan: &PipelinePlan,
    model: &str,
    session_id: &str,
    prompt: &str,
    images: &[Vec<u8>],
    chat_template: bool,
    thinking_enabled: bool,
    chunk_size: u32,
    dtype: WireDtype,
    http: &crate::peer_client::PeerClients,
    routes: &crate::route::RouteTable,
    tunnel: Option<&TunnelOutboundSender>,
    cancellation: &Cancellation,
    reuse_prefix: bool,
    overlap_window: PrefillOverlapWindow,
    resume: Option<PrefillResumable>,
    trace_id: Option<&str>,
    // Labels of a typed decision; the last peer returns `probe_result`.
    probe: Option<&DecisionProbe>,
) -> Result<PrefillOutcome> {
    let head = &plan.steps[0];
    let next_hops = &plan.steps[1..];
    // On the ring, the overlap is done by the hops: each one answers an
    // intermediate chunk right after its own compute and forwards in the
    // background, in order (`ring_overlap` in `infer_server/prefill.rs`). The
    // gateway still sends one chunk at a time; the hop's compute on
    // chunk k+1 runs while the next one processes k.
    let ring_overlap = overlap_window.max_inflight_chunks() > 1 && !next_hops.is_empty();

    let mut chunk_index = resume.as_ref().map(|r| r.from_chunk).unwrap_or(0);
    let mut prompt_tokens = resume.as_ref().map(|r| r.prompt_tokens).unwrap_or(0);
    let mut cached_tokens = resume.as_ref().map(|r| r.cached_tokens).unwrap_or(0);
    let mut next_start_pos = resume.as_ref().map(|r| r.start_pos);
    let started = Instant::now();
    let mut trace = resume
        .as_ref()
        .and_then(|resume| resume.trace.as_deref())
        .cloned()
        .unwrap_or_else(|| {
            trace_id
                .map(|id| RequestTrace::from_plan_with_trace_id(id, model, plan))
                .unwrap_or_else(|| RequestTrace::from_plan(model, plan))
        });
    trace.prefill_overlap_enabled = ring_overlap;
    // Sealed once for every chunk of this prefill (`onion.rs`).
    let route = crate::onion::seal_route(&plan.steps)?;
    // One chunk in compute and one in forwarding per hop: the effective depth.
    trace.prefill_max_inflight_chunks = if ring_overlap { 2 } else { 1 };

    loop {
        check_cancelled(cancellation)?;
        let mut head_meta = head_prefill_meta(
            session_id,
            chunk_index,
            chunk_size,
            next_hops.is_empty(),
            (chunk_index == 0).then_some(prompt),
            chat_template,
            thinking_enabled,
            reuse_prefix && chunk_index == 0,
            next_start_pos,
            trace_id,
        );
        head_meta = add_images_to_head_meta(head_meta, (chunk_index == 0).then_some(images));
        head_meta = add_probe_to_head_meta(head_meta, probe);
        crate::onion::put_sealed(&mut head_meta, &route, plan.steps.len());
        head_meta["exec_start"] = json!(head.exec_start);
        head_meta["exec_end"] = json!(head.exec_end);
        if ring_overlap {
            head_meta["ring_overlap"] = json!(true);
        }

        let sent = cancelable(
            cancellation,
            crate::relay::send_frame_or_tunnel(
                http,
                head,
                tunnel,
                "/v1/prefill",
                &head_meta,
                None,
                dtype,
                dtype.frame_encoding(),
                crate::relay::CHUNK_ATTEMPTS, // retries only failures proven to precede delivery
                &head.node_id,
                |_issue| {},
            ),
        )
        .await
        .map_err(|e| {
            if !is_cancelled(&e) {
                routes.mark_failure(&head.node_id, &head.inference_url);
            }
            let is_safe_resume = chunk_index > 0 && crate::relay::is_pre_delivery_error(&e);
            let failure = ring_relay_error(&head.node_id, e);
            if chunk_index == 0 || is_cancelled(&failure) {
                failure
            } else if is_safe_resume {
                failure.context(PrefillResumable {
                    from_chunk: chunk_index,
                    start_pos: next_start_pos.unwrap_or(0),
                    prompt_tokens,
                    cached_tokens,
                    prefill_sequence_id: None,
                    trace: None,
                })
            } else {
                failure.context(PrefillRebuildRequired {
                    from_chunk: chunk_index,
                    start_pos: next_start_pos.unwrap_or(0),
                    reason: "the chain response is ambiguous and the KV may have advanced",
                })
            }
        })
        .map_err(|error| resume_with_trace(error, &trace, started.elapsed()))?;

        for (i, entry) in crate::relay::bubble_hop_timings(&sent)
            .into_iter()
            .enumerate()
        {
            trace.record_hop_from_json(i, Phase::Prefill, &entry);
        }

        if let Some(n) = sent.meta.get("n_prompt_tokens").and_then(|v| v.as_u64()) {
            prompt_tokens = n as u32;
        }
        // On the ring the head forwards its own decision onward; here we only read
        // what it executed, for telemetry. See `cached_tokens_of`.
        if chunk_index == 0 {
            cached_tokens = cached_tokens_of(&sent.meta);
            trace.record_prefix_decision(&sent.meta, reuse_prefix);
        }
        let more = sent
            .meta
            .get("more_chunks")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let is_final_chunk = !more;
        let chunk_next_pos = if more {
            required_prefill_position(&sent.meta, "next_pos", chunk_index).map_err(|error| {
                error.context(PrefillRebuildRequired {
                    from_chunk: chunk_index,
                    start_pos: next_start_pos.unwrap_or(0),
                    reason: "the head response on the ring did not report the next KV position",
                })
            })?
        } else {
            0
        };

        if is_final_chunk {
            let token_id = sent
                .meta
                .get("token_id")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| anyhow!("last peer returned no token at the end of the prompt"))?
                as u32;
            let chunks = chunk_index + 1;
            info!(
                "prompt ingested in {chunks} chunk(s) of {chunk_size} tokens ({prompt_tokens} tokens) [ring]"
            );
            return Ok(PrefillOutcome {
                token_id,
                probe: sent.meta.get("probe_result").cloned(),
                text: sent
                    .meta
                    .get("text")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string(),
                done: sent
                    .meta
                    .get("done")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                prompt_tokens,
                retained_tokens: retained_tokens_of(&sent.meta, prompt_tokens),
                cached_tokens,
                chunks,
                trace: {
                    trace.finish_prompt(prompt_tokens, cached_tokens);
                    trace.prefill_ms = trace
                        .prefill_ms
                        .saturating_add(started.elapsed().as_millis() as u64);
                    trace
                },
            });
        }

        next_start_pos = Some(chunk_next_pos);
        chunk_index += 1;
    }
}

/// Same chunk-by-chunk loop as `run_ring`, but the chain does not come back:
/// each chunk is dispatched once, to the head, carrying a `reply_to`, and the
/// tail delivers the answer straight to this process (see [`crate::direct`]).
/// One less crossing of the link per chunk than the ring, and — the point of
/// the whole thing — a cost that no longer depends on whether the head happens
/// to live on the machine that took the request. A prefill chunk is ~5 MB of
/// hidden state, so this is also most of the time to the first word.
#[allow(clippy::too_many_arguments)]
pub(super) async fn run_direct(
    plan: &PipelinePlan,
    model: &str,
    session_id: &str,
    prompt: &str,
    images: &[Vec<u8>],
    chat_template: bool,
    thinking_enabled: bool,
    chunk_size: u32,
    dtype: WireDtype,
    http: &crate::peer_client::PeerClients,
    routes: &crate::route::RouteTable,
    direct: &crate::direct::DirectReply,
    tunnel: Option<&TunnelOutboundSender>,
    cancellation: &Cancellation,
    reuse_prefix: bool,
    overlap_window: PrefillOverlapWindow,
    resume: Option<PrefillResumable>,
    trace_id: Option<&str>,
    // Labels of a typed decision; the last peer returns `probe_result`.
    probe: Option<&DecisionProbe>,
) -> Result<PrefillOutcome> {
    let head = &plan.steps[0];
    let next_hops = &plan.steps[1..];

    let started = Instant::now();
    let mut trace = resume
        .as_ref()
        .and_then(|resume| resume.trace.as_deref())
        .cloned()
        .unwrap_or_else(|| {
            trace_id
                .map(|id| RequestTrace::from_plan_with_trace_id(id, model, plan))
                .unwrap_or_else(|| RequestTrace::from_plan(model, plan))
        });
    let window = overlap_window.max_inflight_chunks();
    trace.prefill_overlap_enabled = window > 1 && !next_hops.is_empty();
    trace.prefill_max_inflight_chunks = window as u32;
    let prefill_sequence_id = resume
        .as_ref()
        .and_then(|r| r.prefill_sequence_id.clone())
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    // Retomada: ver `run_with_options`.
    let first_chunk = resume.as_ref().map(|r| r.from_chunk).unwrap_or(0);
    let first_start_pos = resume.as_ref().map(|r| r.start_pos);
    let resume_cached_tokens = resume.as_ref().map(|r| r.cached_tokens).unwrap_or(0);

    // A chunk dispatched to the head, awaiting the result that the tail delivers
    // directly in this process (`await_result_with_ack` on the `ticket`).
    struct HeadChunkDirect {
        chunk_index: u32,
        start_pos: u32,
        ticket: crate::direct::Ticket,
        head_sent: crate::relay::SentFrame,
        more_from_head: bool,
        _permit: OwnedSemaphorePermit,
    }

    enum HeadPumpMessageDirect {
        Chunk(HeadChunkDirect),
        Failure(anyhow::Error),
    }

    let (tx, mut rx) = tokio::sync::mpsc::channel::<HeadPumpMessageDirect>(window.max(1));

    // Head pump: dispatches each chunk to the head serially. The next chunk's
    // `next_pos` comes from the `prompt_progress` of the head's ACK, published
    // ahead precisely so the dispatch does not wait for the previous result.
    // Only the count gate applies here: in the direct reply the head forwards the
    // hidden state to the next hop and the gateway retains no tensor at all, so
    // `reserve_bytes` is not called.
    let head_pump = async {
        let mut idx: u32 = first_chunk;
        let mut start_pos: Option<u32> = first_start_pos;
        let mut last_prompt_tokens: u32 = resume.as_ref().map(|r| r.prompt_tokens).unwrap_or(0);
        loop {
            check_cancelled(cancellation)?;
            let permit = overlap_window.acquire().await?;
            let ticket = direct.ticket_for_hops(plan.steps.len());
            let ticket_id = ticket.id().to_owned();
            let head_sent = match dispatch_direct_prefill(
                plan,
                session_id,
                prompt,
                images,
                chat_template,
                thinking_enabled,
                chunk_size,
                dtype,
                idx,
                reuse_prefix && idx == 0,
                start_pos,
                http,
                routes,
                direct,
                tunnel,
                cancellation,
                ticket.id(),
                &prefill_sequence_id,
                trace_id,
                probe,
            )
            .await
            {
                Ok(v) => v,
                Err(e) if idx == 0 || is_cancelled(&e) => return Err(e),
                Err(e) if crate::relay::is_pre_delivery_error(&e) => {
                    let failure = e.context(PrefillResumable {
                        from_chunk: idx,
                        start_pos: start_pos.unwrap_or(0),
                        prompt_tokens: last_prompt_tokens,
                        cached_tokens: resume_cached_tokens,
                        prefill_sequence_id: Some(prefill_sequence_id.clone()),
                        trace: None,
                    });
                    let _ = tx.send(HeadPumpMessageDirect::Failure(failure)).await;
                    return Ok::<(), anyhow::Error>(());
                }
                Err(e) => {
                    let failure = if crate::relay::is_unknown_session_error(&e) {
                        e
                    } else {
                        e.context(PrefillRebuildRequired {
                            from_chunk: idx,
                            start_pos: start_pos.unwrap_or(0),
                            reason: "the head response is ambiguous and the KV may have advanced",
                        })
                    };
                    let _ = tx.send(HeadPumpMessageDirect::Failure(failure)).await;
                    return Ok::<(), anyhow::Error>(());
                }
            };
            direct.record_transport(&ticket_id, 0, &head_sent);

            let progress = direct_prefill_progress(&head_sent.meta);
            if let Some(n) = progress.get("n_prompt_tokens").and_then(|v| v.as_u64()) {
                last_prompt_tokens = n as u32;
            }
            let more_from_head = progress
                .get("more_chunks")
                .and_then(|value| value.as_bool())
                .unwrap_or(false);
            let next_pos_from_head = if more_from_head {
                match required_prefill_position(progress, "next_pos", idx) {
                    Ok(position) => Some(position),
                    Err(error) => {
                        let failure = error.context(PrefillRebuildRequired {
                            from_chunk: idx,
                            start_pos: start_pos.unwrap_or(0),
                            reason: "the direct head response did not report the next KV position",
                        });
                        let _ = tx.send(HeadPumpMessageDirect::Failure(failure)).await;
                        return Ok::<(), anyhow::Error>(());
                    }
                }
            } else {
                None
            };

            if tx
                .send(HeadPumpMessageDirect::Chunk(HeadChunkDirect {
                    chunk_index: idx,
                    start_pos: start_pos.unwrap_or(0),
                    ticket,
                    head_sent,
                    more_from_head,
                    _permit: permit,
                }))
                .await
                .is_err()
            {
                break;
            }
            if !more_from_head {
                break;
            }
            start_pos = next_pos_from_head;
            idx += 1;
        }
        Ok::<(), anyhow::Error>(())
    };

    // Downstream pump: waits for the result of each chunk in send order.
    // The chain already keeps the forwarding order by `prefill_sequence_id`
    // (`DirectForwardSequence` on the peer); here we only collect in order.
    let drain = async {
        let mut inflight = FuturesOrdered::new();
        let mut head_closed = false;
        let mut head_failure: Option<anyhow::Error> = None;
        let mut prompt_tokens: u32 = 0;
        let mut cached_tokens: u32 = resume_cached_tokens;
        loop {
            check_cancelled(cancellation)?;
            tokio::select! {
                biased;
                maybe = rx.recv(), if !head_closed && inflight.len() < window => {
                    let Some(message) = maybe else {
                        head_closed = true;
                        continue;
                    };
                    let hc = match message {
                        HeadPumpMessageDirect::Chunk(hc) => hc,
                        HeadPumpMessageDirect::Failure(error) => {
                            head_failure = Some(error);
                            head_closed = true;
                            continue;
                        }
                    };
                    let HeadChunkDirect {
                        chunk_index: ci,
                        start_pos: chunk_start_pos,
                        mut ticket,
                        head_sent,
                        more_from_head,
                        _permit,
                    } = hc;
                    let ticket_id = ticket.id().to_owned();
                    trace.track_direct_receipt(
                        direct.trace_inbox(),
                        ticket_id.clone(),
                        Phase::Prefill,
                    );
                    inflight.push_back(async move {
                        let _permit = _permit;
                        let r = cancelable(
                            cancellation,
                            crate::direct::await_result_with_ack(
                                std::future::ready(Ok(head_sent)),
                                &mut ticket,
                                &head.node_id,
                                // A liveness deadline, not a work one: the chunk
                                // may wait in the peer's queue behind another
                                // session (see
                                // `relay::PREFILL_FRAME_DEADLINE_PER_HOP`).
                                crate::relay::prefill_frame_deadline(plan.steps.len()).max(
                                    crate::relay::frame_deadline(
                                        chunk_size as usize,
                                        if ci == 0 { images.len() } else { 0 },
                                        plan.steps.len(),
                                    ),
                                ),
                                |_| {},
                            ),
                        )
                        .await;
                        (ci, chunk_start_pos, more_from_head, ticket_id, r)
                    });
                    let depth = inflight.len() as u32;
                    trace.prefill_pipeline_depth_max =
                        trace.prefill_pipeline_depth_max.max(depth);
                    if depth > 1 {
                        trace.prefill_overlapped_chunks += 1;
                    }
                }
                Some((ci, chunk_start_pos, more_from_head, ticket_id, r)) = inflight.next(), if !inflight.is_empty() => {
                    // Previous chunks have already been accepted by the chain: instead of
                    // redoing the whole prompt, it marks where the gateway resumes.
                    // A session lost on the peer is not resumable (the KV is gone) and falls
                    // into the cold retry.
                    let mark_resumable = |e: anyhow::Error| {
                        if ci > 0 && crate::relay::is_pre_delivery_error(&e) {
                            e.context(PrefillResumable {
                                from_chunk: ci,
                                start_pos: chunk_start_pos,
                                prompt_tokens,
                                cached_tokens,
                                prefill_sequence_id: Some(prefill_sequence_id.clone()),
                                trace: None,
                            })
                        } else if ci > 0
                            && !is_cancelled(&e)
                            && !crate::relay::is_unknown_session_error(&e)
                        {
                            // The direct result may have come from any
                            // hop of the chain; at that point the chunk's KV may
                            // have advanced, so a repeat requires a rebuild.
                            e.context(PrefillRebuildRequired {
                                from_chunk: ci,
                                start_pos: chunk_start_pos,
                                reason: "the direct response is ambiguous and the KV may have advanced",
                            })
                        } else {
                            e
                        }
                    };
                    let meta = match r {
                        Ok(meta) => meta,
                        Err(e) => {
                            if !is_cancelled(&e) {
                                routes.mark_failure(&head.node_id, &head.inference_url);
                            }
                            return Err(resume_with_trace(
                                mark_resumable(ring_relay_error(&head.node_id, e)),
                                &trace,
                                started.elapsed(),
                            ));
                        }
                    };
                    if let Some(error) = direct_failure(plan, routes, &meta) {
                        return Err(resume_with_trace(
                            mark_resumable(error),
                            &trace,
                            started.elapsed(),
                        ));
                    }
                    record_direct_hops(
                        &mut trace,
                        Phase::Prefill,
                        &meta,
                        Some(&ticket_id),
                    );
                    if let Some(n) = meta.get("n_prompt_tokens").and_then(|v| v.as_u64()) {
                        prompt_tokens = n as u32;
                    }
                    if ci == 0 {
                        cached_tokens = cached_tokens_of(&meta);
                        trace.record_prefix_decision(&meta, reuse_prefix);
                    }
                    let more = meta
                        .get("more_chunks")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(more_from_head);
                    if !more {
                        return Ok::<_, anyhow::Error>((meta, ci + 1, prompt_tokens, cached_tokens));
                    }
                }
                else => {
                    if let Some(error) = head_failure.take() {
                        return Err(resume_with_trace(error, &trace, started.elapsed()));
                    }
                    return Err(anyhow!(
                        "prefill pipeline (direct reply) closed without the final chunk"
                    ));
                }
            }
        }
    };

    let (_, (final_meta, chunks, prompt_tokens, cached_tokens)) =
        tokio::try_join!(head_pump, drain)?;

    let token_id = final_meta
        .get("token_id")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| anyhow!("last peer returned no token at the end of the prompt"))?
        as u32;
    info!(
        "prompt ingested in {chunks} chunk(s) of {chunk_size} tokens ({prompt_tokens} tokens) [direct reply]"
    );
    Ok(PrefillOutcome {
        token_id,
        probe: final_meta.get("probe_result").cloned(),
        text: final_meta
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        done: final_meta
            .get("done")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        prompt_tokens,
        retained_tokens: retained_tokens_of(&final_meta, prompt_tokens),
        cached_tokens,
        chunks,
        trace: {
            trace.finish_prompt(prompt_tokens, cached_tokens);
            trace.prefill_ms = trace
                .prefill_ms
                .saturating_add(started.elapsed().as_millis() as u64);
            trace
        },
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn dispatch_direct_prefill(
    plan: &PipelinePlan,
    session_id: &str,
    prompt: &str,
    images: &[Vec<u8>],
    chat_template: bool,
    thinking_enabled: bool,
    chunk_size: u32,
    dtype: WireDtype,
    chunk_index: u32,
    reuse_prefix: bool,
    start_pos: Option<u32>,
    http: &crate::peer_client::PeerClients,
    routes: &crate::route::RouteTable,
    direct: &crate::direct::DirectReply,
    tunnel: Option<&TunnelOutboundSender>,
    cancellation: &Cancellation,
    ticket: &str,
    prefill_sequence_id: &str,
    trace_id: Option<&str>,
    // Labels of a typed decision; the last peer returns `probe_result`.
    probe: Option<&DecisionProbe>,
) -> Result<crate::relay::SentFrame> {
    let head = &plan.steps[0];
    let next_hops = &plan.steps[1..];
    let mut head_meta = head_prefill_meta(
        session_id,
        chunk_index,
        chunk_size,
        next_hops.is_empty(),
        (chunk_index == 0).then_some(prompt),
        chat_template,
        thinking_enabled,
        reuse_prefix,
        start_pos,
        trace_id,
    );
    head_meta = add_images_to_head_meta(head_meta, (chunk_index == 0).then_some(images));
    head_meta = add_probe_to_head_meta(head_meta, probe);
    crate::onion::put_route(&mut head_meta, &plan.steps)?;
    head_meta["reply_to"] = direct.reply_to(ticket);
    head_meta["prefill_sequence_id"] = json!(prefill_sequence_id);
    head_meta["exec_start"] = json!(head.exec_start);
    head_meta["exec_end"] = json!(head.exec_end);
    cancelable(
        cancellation,
        crate::relay::send_frame_or_tunnel(
            http,
            head,
            tunnel,
            "/v1/prefill",
            &head_meta,
            None,
            dtype,
            head.frame_encoding(),
            crate::relay::CHUNK_ATTEMPTS,
            &head.node_id,
            |_issue| {},
        ),
    )
    .await
    .map_err(|e| {
        if !is_cancelled(&e) {
            routes.mark_failure(&head.node_id, &head.inference_url);
        }
        ring_relay_error(&head.node_id, e)
    })
}

/// The chain answered, but with a hop's failure in place of the result.
///
/// It is worth more than the expired deadline: it names the node that died - which is almost never
/// the one we dispatched to - and marks **that one** for route re-measurement.
pub(super) fn direct_failure(
    plan: &PipelinePlan,
    routes: &crate::route::RouteTable,
    meta: &serde_json::Value,
) -> Option<anyhow::Error> {
    let failure = crate::direct::result_failure(meta)?;
    if let Some(step) = plan
        .steps
        .iter()
        .find(|s| s.node_id == failure.failed_node_id)
    {
        routes.mark_failure(&step.node_id, &step.inference_url);
    }
    Some(anyhow!(
        "pipeline failed at {}: {} — {}",
        failure.failed_node_id,
        failure.kind,
        failure.message
    ))
}

/// Folds the telemetry accumulated on the way out into the `RequestTrace`.
///
/// Direct mode receives one piece of evidence per traversal in a separate message.
/// Without this list, the total time cannot be safely divided among the
/// hops and the trace must stay incomplete rather than invent an attribution.
pub(super) fn record_direct_hops(
    trace: &mut RequestTrace,
    phase: Phase,
    meta: &serde_json::Value,
    ticket_id: Option<&str>,
) {
    let awaiting_receipts = ticket_id.is_some() && trace.has_pending_direct_receipt();
    let mut hops: Vec<serde_json::Value> = meta
        .get("hop_timings")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if let Some(traversals) = meta
        .get("transport_traversals")
        .and_then(|value| value.as_array())
    {
        if traversals.len() != hops.len() {
            if !awaiting_receipts {
                trace.transport_trace_complete = false;
            }
        }
        for traversal in traversals {
            let Some(destination) = traversal.get("hop_index").and_then(|value| value.as_u64())
            else {
                if !awaiting_receipts {
                    trace.transport_trace_complete = false;
                }
                continue;
            };
            let Some(hop) = hops.get_mut(destination as usize) else {
                if !awaiting_receipts {
                    trace.transport_trace_complete = false;
                }
                continue;
            };
            let destination = destination as usize;
            if let Some(ticket_id) = ticket_id {
                if !trace.mark_direct_transport_receipt(ticket_id, phase, destination) {
                    continue;
                }
            }
            let Some(to_node_id) = trace.hops.get(destination).map(|hop| hop.node_id.clone())
            else {
                if !awaiting_receipts {
                    trace.transport_trace_complete = false;
                }
                continue;
            };
            let from_node_id = if destination == 0 {
                "gateway".to_owned()
            } else if let Some(hop) = trace.hops.get(destination.saturating_sub(1)) {
                hop.node_id.clone()
            } else {
                if !awaiting_receipts {
                    trace.transport_trace_complete = false;
                }
                continue;
            };
            // A direct hop answers its caller with an ACK before the tail
            // delivers the result. Its transport receipt therefore carries
            // processing_ms=0, while the matching hop_timing has the callee's
            // measured processing. Use that authoritative value for the TCP
            // residual; QUIC uses its own wire RTT below instead.
            let hop_processing_ms = hop
                .get("processing_ms")
                .and_then(|value| value.as_u64())
                .unwrap_or(0);
            let mut transport = traversal.clone();
            if transport
                .get("processing_ms")
                .and_then(|value| value.as_u64())
                .unwrap_or(0)
                == 0
                && hop_processing_ms > 0
            {
                transport["processing_ms"] = serde_json::json!(hop_processing_ms);
            }
            for field in [
                "round_trip_ms",
                "processing_ms",
                "transport_rtt_us",
                "bytes_sent",
                "bytes_received",
                "client_encode_ms",
                "client_f16_encode_ms",
                "client_f16_decode_ms",
                "response_headers_ms",
                "response_body_ms",
                "client_decode_ms",
                "tls",
                "tls_handshake_ms",
                "transport",
                "transport_fallback",
                "transport_fallback_reason",
            ] {
                if let Some(value) = transport.get(field) {
                    hop[field] = value.clone();
                }
            }
            trace.record_cycle_transport(
                phase,
                &from_node_id,
                &to_node_id,
                TransportTrace::from_json(&transport),
            );
        }
    } else {
        if !awaiting_receipts {
            trace.transport_trace_complete = false;
        }
    }
    for (i, entry) in hops.iter().enumerate() {
        trace.record_hop_from_json(i, phase, entry);
    }
    if let Some(mut return_transport) = meta.get("pipeline_return_transport").cloned() {
        let missing_rtt = return_transport.get("round_trip_ms").is_none()
            || return_transport
                .get("round_trip_ms")
                .is_some_and(serde_json::Value::is_null);
        if missing_rtt {
            return_transport["round_trip_ms"] = return_transport
                .get("rtt_ms")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
        }
        let has_rtt = return_transport
            .get("round_trip_ms")
            .and_then(serde_json::Value::as_u64)
            .is_some();
        if let Some(from_node_id) = trace.hops.last().map(|hop| hop.node_id.clone()) {
            if has_rtt {
                trace.record_cycle_return(
                    phase,
                    &from_node_id,
                    TransportTrace::from_json(&return_transport),
                );
            }
        } else {
            trace.transport_trace_complete = false;
        }
    }
    if let Some(complete) = meta
        .get("transport_trace_complete")
        .and_then(|value| value.as_bool())
    {
        if !awaiting_receipts {
            trace.transport_trace_complete &= complete;
        }
    }
    trace.total_bytes_received += meta
        .get("result_bytes")
        .and_then(|value| value.as_u64())
        .unwrap_or(0);
}

/// One chunk to one peer, retried only when the transport proves that the
/// request body never reached the peer. An ambiguous response is not repeated
/// because the remote KV may already have advanced. Thin wrapper over
/// `relay::send_frame`, which also backs the ring-mode relay calls a hop makes
/// to its own next hop (`infer_server.rs`); this function just supplies the
/// `/v1/prefill` path, the retry count, and turns `SendIssue`s into
/// `TraceIssue`s on the gateway's `RequestTrace`.
#[allow(clippy::too_many_arguments)]
pub(super) async fn send_chunk(
    http: &crate::peer_client::PeerClients,
    routes: &crate::route::RouteTable,
    step: &crate::pipeline::PipelineStep,
    tunnel: Option<&TunnelOutboundSender>,
    meta: &serde_json::Value,
    tensor: Option<(&[f32], TensorShape)>,
    dtype: WireDtype,
    encoding: FrameEncoding,
    chunk_index: u32,
    trace: &mut RequestTrace,
    hop: usize,
    phase: Phase,
    cancellation: &Cancellation,
) -> Result<(serde_json::Value, Option<(Vec<f32>, TensorShape)>)> {
    check_cancelled(cancellation)?;
    let node_id = &step.node_id;
    let peer_label = format!("{node_id} (chunk {chunk_index})");
    let mut issues = Vec::new();
    let result = cancelable(
        cancellation,
        crate::relay::send_frame_or_tunnel(
            http,
            step,
            tunnel,
            "/v1/prefill",
            meta,
            tensor,
            dtype,
            encoding,
            CHUNK_ATTEMPTS,
            &peer_label,
            |issue| issues.push(issue),
        ),
    )
    .await;

    for issue in issues {
        trace.record_issue(TraceIssue::new(
            Some(hop),
            node_id,
            phase,
            match issue.kind {
                crate::relay::SendIssueKind::Timeout => TraceIssueKind::Timeout,
                crate::relay::SendIssueKind::Transport => TraceIssueKind::Transport,
                crate::relay::SendIssueKind::Http => TraceIssueKind::Http,
                crate::relay::SendIssueKind::Protocol => TraceIssueKind::Protocol,
            },
            issue.attempt,
            issue.message,
        ));
    }

    let sent = result.map_err(|e| {
        // Waiting for the 5-minute cycle would mean failing everything that arrived
        // in the meantime. The next measurement re-picks. A successful recovery
        // via tunnel never gets here - only the final failure marks the
        // route as bad.
        if !is_cancelled(&e) {
            routes.mark_failure(node_id, &step.inference_url);
        }
        e
    })?;
    trace.record_hop_from_sent(hop, phase, &sent);
    trace.record_transport(hop, phase, TransportTrace::from_sent(&sent));
    Ok((sent.meta, sent.tensor))
}
