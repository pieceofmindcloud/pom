//! The visitor's side at run time (visitor verification spec, 3, 5 and 11):
//! the asks for material, made at random over the day from a budget per
//! network; the checks of the answers whose material came, one at a time
//! while this machine is idle; and what the operator sees of them.
//!
//! Asking does not depend on checking: every visitor asks (the default
//! budget is not zero), and an answer it does not check is a decoy whose
//! material is dropped once its digests are compared.

use super::check::{self, Backend, Checker};
use super::stamp::{self, Material, StampClaims};
use super::visitor::{self, KeptStamp};
use crate::gateway::GatewayState;
use crate::memberships::NetworkId;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// How long an entry node has to produce an answer's material (spec 3).
pub(crate) const ASK_DEADLINE_SECS: i64 = 3_600;
/// How often an unanswered ask is sent again within that hour.
const RETRY_SECS: i64 = 300;
const TICK: Duration = Duration::from_secs(30);
const ASK_TIMEOUT: Duration = Duration::from_secs(30);
/// How far back the network's status looks.
const STATUS_WINDOW_SECS: i64 = 7 * 86_400;
/// Sampled failures within the window that make a network `failing`
/// rather than `suspicious`.
const SAMPLED_FAILS_FAILING: usize = 3;
/// The tail of a received text that may be missing from the material: the
/// last generated token is not fed back to the head, so its sequence lacks
/// it when the answer stopped on its ceiling.
const LAST_TOKEN_SLACK_CHARS: usize = 16;

static NEXT_ASK: Mutex<Option<HashMap<String, i64>>> = Mutex::new(None);
static LAST_TRY: Mutex<Option<HashMap<String, i64>>> = Mutex::new(None);
static CHECKING: AtomicBool = AtomicBool::new(false);
/// `(finished at, re-run milliseconds)` of the last day's checks.
static WORK: Mutex<Vec<(i64, u64)>> = Mutex::new(Vec::new());

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Takes this machine's one check slot; `false` while a check runs.
pub(crate) fn begin_check() -> bool {
    !CHECKING.swap(true, Ordering::SeqCst)
}

pub(crate) fn end_check() {
    CHECKING.store(false, Ordering::SeqCst);
}

/// Started with the gateway's companions.
pub(crate) fn spawn(state: GatewayState) {
    tokio::spawn(async move {
        loop {
            tick(&state).await;
            tokio::time::sleep(TICK).await;
        }
    });
}

/// What this machine does for one network it visits.
#[derive(Clone, Debug)]
struct Plan {
    network: String,
    verify: bool,
    asks_per_day: u32,
}

async fn plans(state: &GatewayState) -> Vec<Plan> {
    let config = state.auth.read().await;
    config
        .memberships
        .remote
        .iter()
        .filter(|m| m.role == crate::memberships::RemoteRole::Visitor)
        .map(|m| Plan {
            network: m.network_id.as_str().to_string(),
            verify: m.verify_answers,
            asks_per_day: m.asks_per_day.unwrap_or(super::DEFAULT_ASKS_PER_DAY),
        })
        .collect()
}

/// An exponential gap around the budget's rate, in seconds.
fn exp_gap(asks_per_day: u32) -> i64 {
    let mean = 86_400.0 / f64::from(asks_per_day.max(1));
    let u: f64 = 1.0 - rand::random::<f64>();
    ((-u.ln()) * mean).ceil().max(1.0) as i64
}

async fn tick(state: &GatewayState) {
    let now = now();
    let db = state.database.clone();
    for plan in plans(state).await {
        let due = {
            let mut guard = NEXT_ASK.lock().expect("ask schedule");
            let next = guard.get_or_insert_with(HashMap::new);
            if plan.asks_per_day == 0 {
                next.remove(&plan.network);
                false
            } else {
                let at = next
                    .entry(plan.network.clone())
                    .or_insert_with(|| now + exp_gap(plan.asks_per_day));
                if now >= *at {
                    *at = now + exp_gap(plan.asks_per_day);
                    true
                } else {
                    false
                }
            }
        };
        if !due {
            continue;
        }
        // Uniform over every stamp still kept, not mostly recent ones.
        let since = now - super::STAMP_KEEP_SECS;
        let Ok(rids) = visitor::unasked(&db, &plan.network, since) else {
            continue;
        };
        if rids.is_empty() {
            continue;
        }
        let rid = rids[rand::random::<usize>() % rids.len()].clone();
        if visitor::mark_asked(&db, &rid, now, !plan.verify).is_ok() {
            ask(state, &rid).await;
        }
    }
    // Asks still waiting: again every few minutes, `missing` past the hour.
    if let Ok(awaiting) = visitor::awaiting(&db) {
        for kept in awaiting {
            let asked_at = kept.asked_at.unwrap_or(now);
            if now - asked_at > ASK_DEADLINE_SECS {
                settle(
                    state,
                    &kept,
                    "missing",
                    json!({ "reason": "the entry node did not hand the material over within an hour" }),
                );
                continue;
            }
            let retry = {
                let mut guard = LAST_TRY.lock().expect("ask retries");
                let tries = guard.get_or_insert_with(HashMap::new);
                let last = tries.get(&kept.rid).copied().unwrap_or(asked_at);
                last + RETRY_SECS <= now
            };
            if retry {
                ask(state, &kept.rid).await;
            }
        }
    }
    let idle = state.loads.load(&state.network.node_id).await == 0;
    if idle && begin_check() {
        match visitor::next_queued(&db) {
            Ok(Some((kept, material))) => {
                let state = state.clone();
                tokio::spawn(async move {
                    let (outcome, detail) = check_one(&state, &kept, &material).await;
                    settle(&state, &kept, outcome, detail);
                    end_check();
                });
            }
            _ => end_check(),
        }
    }
    report_failures(state).await;
}

/// Sends each failed answer's report to the network's principal (spec 6),
/// again every few minutes while it is not in sight. The principal's
/// refusal is kept and the report not sent again.
async fn report_failures(state: &GatewayState) {
    let Ok(pending) = visitor::unreported(&state.database, now() - super::STAMP_KEEP_SECS) else {
        return;
    };
    for (kept, material) in pending {
        let key = format!("report:{}", kept.rid);
        let due = {
            let mut guard = LAST_TRY.lock().expect("ask retries");
            let tries = guard.get_or_insert_with(HashMap::new);
            let due = tries
                .get(&key)
                .is_none_or(|last| last + RETRY_SECS <= now());
            if due {
                tries.insert(key.clone(), now());
            }
            due
        };
        if !due {
            continue;
        }
        let body = super::reports::report_body(&kept, material.as_deref());
        let answer = match send(
            state,
            &kept.network_id,
            Target::Principal,
            super::reports::REPORT_PATH,
            &body,
        )
        .await
        {
            Ok(answer) => answer,
            Err(error) => {
                tracing::debug!(
                    "attestation: the report of {} not delivered: {error:#}",
                    kept.rid
                );
                continue;
            }
        };
        let status = answer.status();
        let note = if status.is_success() {
            None
        } else if status.is_client_error() {
            let value: Value = answer.json().await.unwrap_or_default();
            Some(
                value["reason"]
                    .as_str()
                    .unwrap_or(status.as_str())
                    .to_string(),
            )
        } else {
            continue;
        };
        if let Err(error) =
            visitor::mark_reported(&state.database, &kept.rid, now(), note.as_deref())
        {
            tracing::warn!(
                "attestation: the report of {} was not marked: {error:#}",
                kept.rid
            );
        }
        if let Ok(mut tries) = LAST_TRY.lock() {
            if let Some(tries) = tries.as_mut() {
                tries.remove(&key);
            }
        }
    }
}

/// Asks the entry node that stamped `rid` for its material.
async fn ask(state: &GatewayState, rid: &str) {
    LAST_TRY
        .lock()
        .expect("ask retries")
        .get_or_insert_with(HashMap::new)
        .insert(rid.to_string(), now());
    let Ok(Some(kept)) = visitor::stamp_by_rid(&state.database, rid) else {
        return;
    };
    let body = json!({ "rid": rid });
    let answer = match send(
        state,
        &kept.network_id,
        Target::Entry(&kept.entry),
        super::routes::ATTESTATION_PATH,
        &body,
    )
    .await
    {
        Ok(answer) => answer,
        Err(error) => {
            tracing::debug!("attestation: ask for {rid} not delivered: {error:#}");
            return;
        }
    };
    let status = answer.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        settle(
            state,
            &kept,
            "missing",
            json!({ "reason": "the entry node keeps no such answer" }),
        );
        return;
    }
    if !status.is_success() {
        return;
    }
    let Ok(value) = answer.json::<Value>().await else {
        return;
    };
    let Ok(material) = serde_json::from_value::<Material>(value["material"].clone()) else {
        settle(
            state,
            &kept,
            "tampered",
            json!({ "reason": "the entry node answered no readable material" }),
        );
        return;
    };
    received_material(state, &kept, material);
}

/// Compares the material with the stamp, then drops it (a decoy) or queues
/// its check.
fn received_material(state: &GatewayState, kept: &KeptStamp, material: Material) {
    let claims = match stamp::open(&kept.stamp) {
        Ok(claims) => claims,
        Err(error) => {
            settle(
                state,
                kept,
                "cannot",
                json!({ "reason": format!("the stamp no longer opens: {error:#}") }),
            );
            return;
        }
    };
    if let Err(error) = stamp::matches(&claims, &material) {
        settle(
            state,
            kept,
            "tampered",
            json!({ "reason": format!("{error:#}") }),
        );
        return;
    }
    if kept.decoy {
        settle(state, kept, "asked", json!({}));
        return;
    }
    match serde_json::to_string(&material) {
        Ok(text) => {
            if let Err(error) = visitor::queue(&state.database, &kept.rid, &text) {
                tracing::warn!(
                    "attestation: the check of {} was not queued: {error:#}",
                    kept.rid
                );
            }
        }
        Err(_) => settle(
            state,
            kept,
            "cannot",
            json!({ "reason": "the material could not be kept" }),
        ),
    }
}

/// Whom a visitor's call goes to: the entry node that stamped an answer, or
/// the network's principal.
enum Target<'a> {
    Entry(&'a str),
    Principal,
}

/// Sends a signed call to `target` in the network `network_id` names.
async fn send(
    state: &GatewayState,
    network_id: &str,
    target: Target<'_>,
    path: &str,
    body: &Value,
) -> anyhow::Result<reqwest::Response> {
    let own = NetworkId::of_document(&state.admin_trust.document());
    if own.as_str() == network_id {
        let node = match target {
            Target::Entry(entry) => entry.to_string(),
            Target::Principal => state.admin_trust.document().principal().node_id,
        };
        let peer = state
            .all_peers()
            .await
            .into_iter()
            .find(|peer| peer.node_id == node)
            .ok_or_else(|| anyhow::anyhow!("that node is not in sight"))?;
        return state
            .control_post_json(&peer, path, body, ASK_TIMEOUT)
            .await;
    }
    let network = NetworkId::new(network_id);
    let context = crate::registry::get()
        .and_then(|registry| registry.get(&network))
        .ok_or_else(|| anyhow::anyhow!("the network is not connected"))?;
    let peer = match target {
        Target::Entry(entry) => crate::delegation::membership_entry_nodes(&context)
            .await
            .into_iter()
            .find(|peer| peer.node_id == entry),
        Target::Principal => {
            let (_, trust) = context
                .admission_parts()
                .ok_or_else(|| anyhow::anyhow!("the network is not connected"))?;
            let principal = trust.document().principal().node_id;
            context
                .alive_peers()
                .await
                .into_iter()
                .find(|peer| peer.node_id == principal)
        }
    }
    .ok_or_else(|| anyhow::anyhow!("that node is not in sight"))?;
    crate::admin::post_internal_json_in(state, &context, &network, &peer, path, body, ASK_TIMEOUT)
        .await
}

/// Records an outcome, and what the operator is told of it (spec 11).
fn settle(state: &GatewayState, kept: &KeptStamp, outcome: &str, detail: Value) {
    let at = now();
    if let Err(error) = visitor::set_outcome(
        &state.database,
        &kept.rid,
        outcome,
        &detail.to_string(),
        kept.decoy,
        at,
    ) {
        tracing::warn!(
            "attestation: the outcome of {} was not kept: {error:#}",
            kept.rid
        );
    }
    if let Ok(mut tries) = LAST_TRY.lock() {
        if let Some(tries) = tries.as_mut() {
            tries.remove(&kept.rid);
        }
    }
    let sampled = detail["verdict"]["strength"].as_str() == Some("likely");
    let (kind, level, summary) = match outcome {
        "missing" => (
            "verification_missing",
            crate::network_journal::Level::Error,
            format!("The network did not answer for an answer of {}", kept.model),
        ),
        "tampered" => (
            "verification_failed",
            crate::network_journal::Level::Error,
            format!(
                "An answer of {} does not match what the network stamped",
                kept.model
            ),
        ),
        "fail" if !sampled => (
            "verification_failed",
            crate::network_journal::Level::Error,
            format!("An answer of {} failed its check", kept.model),
        ),
        "fail" => (
            "verification_suspicious",
            crate::network_journal::Level::Warn,
            format!("A sampled answer of {} failed its check", kept.model),
        ),
        _ => return,
    };
    crate::network_journal::note_in(
        state,
        &kept.network_id,
        level,
        kind,
        &summary,
        json!({ "rid": kept.rid, "model": kept.model, "outcome": outcome }),
    );
}

/// Where this machine re-runs: the backend llama.cpp takes here.
async fn local_backend() -> Backend {
    if cfg!(feature = "metal") {
        return Backend::Metal;
    }
    let gpus = crate::sysmon::sample().await.gpus;
    if cfg!(feature = "cuda")
        && gpus
            .iter()
            .any(|gpu| matches!(gpu.vendor, crate::sysmon::GpuVendor::Nvidia))
    {
        return Backend::Cuda;
    }
    if cfg!(feature = "vulkan") && !gpus.is_empty() {
        if gpus
            .iter()
            .any(|gpu| matches!(gpu.vendor, crate::sysmon::GpuVendor::Amd))
        {
            return Backend::Rocm;
        }
        return Backend::Vulkan;
    }
    Backend::Cpu
}

/// The local whole model the stamp names: a catalog model of the same
/// name whose identity matches (its sha256, from the hash cache when this
/// file was read before, or its `pom_id`).
async fn find_model(
    state: &GatewayState,
    claim: &stamp::ModelClaim,
) -> Option<(String, Option<u32>)> {
    let name = claim
        .label
        .split('@')
        .next()
        .unwrap_or_default()
        .to_string();
    let catalog = crate::webui::catalog_for_attestation(state).await;
    for model in catalog
        .models
        .iter()
        .filter(|m| !m.is_shard() && m.name == name)
    {
        if let Some(pom_id) = claim.identity.strip_prefix("pom:") {
            if model.pom_id.as_deref() == Some(pom_id) {
                return Some((model.path.clone(), model.total_layers));
            }
            continue;
        }
        let Some(sha256) = claim.identity.strip_prefix("sha256:") else {
            continue;
        };
        let path = model.path.clone();
        let hashed = tokio::task::spawn_blocking(move || {
            crate::webui::hash_source_with_progress(std::path::Path::new(&path), |_, _| {})
        })
        .await;
        if matches!(hashed, Ok(Ok(ref local)) if local == sha256) {
            return Some((model.path.clone(), model.total_layers));
        }
    }
    None
}

fn cannot(reason: impl Into<String>) -> (&'static str, Value) {
    ("cannot", json!({ "reason": reason.into() }))
}

/// One check: the sampler and tolerances, the local model, the re-run, the
/// token test and the text binding (spec 5).
async fn check_one(
    state: &GatewayState,
    kept: &KeptStamp,
    material: &str,
) -> (&'static str, Value) {
    let Ok(material) = serde_json::from_str::<Material>(material) else {
        return cannot("the kept material is unreadable");
    };
    verify(state, &kept.stamp, &kept.received, &material).await
}

/// The check of one stamped answer from its stamp, the text received and
/// the material: what a visitor runs, and what a principal runs again on a
/// visitor's report (`super::reports`). One at a time (`begin_check`).
pub(crate) async fn verify(
    state: &GatewayState,
    stamp_token: &str,
    received: &str,
    material: &Material,
) -> (&'static str, Value) {
    let Ok(claims) = stamp::open(stamp_token) else {
        return cannot("the stamp no longer opens");
    };
    let (prompt, output) = match stamp::matches(&claims, material) {
        Ok(split) => split,
        Err(error) => return ("tampered", json!({ "reason": format!("{error:#}") })),
    };
    let sampling: Value = serde_json::from_str(&material.sampling).unwrap_or_default();
    let sampler = match check::Sampler::from_report(&sampling) {
        Ok(sampler) => sampler,
        Err(unsupported) => {
            return cannot(format!("the sampler is not checkable: {unsupported:?}"))
        }
    };
    let stages: Vec<stamp::Stage> = serde_json::from_str(&material.stages).unwrap_or_default();
    let backend = local_backend().await;
    let lossy = super::rerun::crossed_lossy(&stages);
    let Some(tolerances) = check::calibrated(backend, sampler.greedy(), lossy) else {
        return cannot(format!(
            "no calibrated tolerances for {backend:?} on this answer's mode"
        ));
    };
    let Some((path, total)) = find_model(state, &claims.model).await else {
        return cannot("this machine does not hold the model the stamp names");
    };
    let Some(total) = total else {
        return cannot("the local model's layer count is unknown");
    };
    let tokens: Vec<i32> = prompt.iter().chain(output.iter()).copied().collect();
    let prompt_len = prompt.len();
    let reasoning_budget = sampler.reasoning_budget;
    let checker = Checker::new(sampler, tolerances);
    let started = std::time::Instant::now();
    let run = tokio::task::spawn_blocking(move || {
        super::rerun::rerun(
            &path,
            total,
            &stages,
            &tokens,
            prompt_len,
            checker,
            reasoning_budget,
        )
    })
    .await;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    if let Ok(mut work) = WORK.lock() {
        let at = now();
        work.retain(|(when, _)| at - when < 86_400);
        work.push((at, elapsed_ms));
    }
    let run = match run {
        Ok(Ok(run)) => run,
        Ok(Err(error)) => return cannot(format!("the re-run failed: {error:#}")),
        Err(_) => return cannot("the re-run stopped"),
    };
    if let Err(reason) = bind(received, &run.output_text) {
        return (
            "tampered",
            json!({ "reason": reason, "elapsed_ms": elapsed_ms }),
        );
    }
    let outcome = match run.verdict {
        check::Verdict::Pass { .. } => "pass",
        check::Verdict::Fail { .. } => "fail",
    };
    (
        outcome,
        json!({
            "verdict": run.verdict,
            "elapsed_ms": elapsed_ms,
            "backend": format!("{backend:?}"),
            "model_identity": claims.model.identity,
            "lossy": lossy,
        }),
    )
}

/// The visible text of a relayed answer: its content and its reasoning, from
/// an OpenAI or Anthropic answer, streamed or not.
pub(crate) fn visible_parts(received: &str) -> (String, String) {
    let mut content = String::new();
    let mut reasoning = String::new();
    let mut take = |value: &Value| {
        // OpenAI, blocking and streamed.
        if let Some(choice) = value["choices"].get(0) {
            for part in [&choice["message"], &choice["delta"]] {
                if let Some(text) = part["content"].as_str() {
                    content.push_str(text);
                }
                if let Some(text) = part["reasoning_content"].as_str() {
                    reasoning.push_str(text);
                }
            }
        }
        // Anthropic, blocking.
        if let Some(blocks) = value["content"].as_array() {
            for block in blocks {
                match block["type"].as_str() {
                    Some("text") => content.push_str(block["text"].as_str().unwrap_or_default()),
                    Some("thinking") => {
                        reasoning.push_str(block["thinking"].as_str().unwrap_or_default())
                    }
                    _ => {}
                }
            }
        }
        // Anthropic, streamed.
        if value["type"].as_str() == Some("content_block_delta") {
            let delta = &value["delta"];
            match delta["type"].as_str() {
                Some("text_delta") => content.push_str(delta["text"].as_str().unwrap_or_default()),
                Some("thinking_delta") => {
                    reasoning.push_str(delta["thinking"].as_str().unwrap_or_default())
                }
                _ => {}
            }
        }
    };
    let trimmed = received.trim_start();
    if trimmed.starts_with('{') {
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            take(&value);
        }
    } else {
        for line in received.lines() {
            if let Some(data) = line.strip_prefix("data:") {
                if let Ok(value) = serde_json::from_str::<Value>(data.trim()) {
                    take(&value);
                }
            }
        }
    }
    (content, reasoning)
}

fn squeeze(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The text binding (implementation notes): each visible part, whitespace
/// removed, appears in the detokenized output, whitespace removed. Tool call
/// arguments are left out (the adapters re-serialize them), and so is a
/// received text past the kept cap.
pub(crate) fn bind(received: &str, output_text: &str) -> Result<(), String> {
    if received.len() >= stamp::RECEIVED_CAP {
        return Ok(());
    }
    let (content, reasoning) = visible_parts(received);
    let output = squeeze(output_text);
    for (name, part) in [("content", content), ("reasoning", reasoning)] {
        let part = squeeze(&part);
        if part.is_empty() || output.contains(&part) {
            continue;
        }
        let chars: Vec<char> = part.chars().collect();
        let held = (1..=LAST_TOKEN_SLACK_CHARS.min(chars.len().saturating_sub(1))).any(|cut| {
            // Only the very end can be missing: the shortened text must end
            // the output.
            let shorter: String = chars[..chars.len() - cut].iter().collect();
            output.ends_with(&shorter)
        });
        if !held {
            return Err(format!(
                "the {name} received is not the output the network stamped"
            ));
        }
    }
    Ok(())
}

/// The network's status from its recent outcomes (spec 11).
pub(crate) fn status(verify: bool, recent: &[KeptStamp]) -> &'static str {
    let mut sampled_fails = 0;
    let mut checked = false;
    let mut cannot = false;
    for kept in recent {
        let detail: Value = kept
            .detail
            .as_deref()
            .and_then(|d| serde_json::from_str(d).ok())
            .unwrap_or_default();
        match kept.outcome.as_deref() {
            Some("missing") | Some("tampered") => return "failing",
            Some("fail") if detail["verdict"]["strength"].as_str() == Some("likely") => {
                sampled_fails += 1;
                checked = true;
            }
            Some("fail") => return "failing",
            Some("pass") => checked = true,
            Some("cannot") => cannot = true,
            _ => {}
        }
    }
    if sampled_fails >= SAMPLED_FAILS_FAILING {
        return "failing";
    }
    if sampled_fails > 0 {
        return "suspicious";
    }
    if !verify {
        return "not_checked_here";
    }
    if checked {
        return "verified";
    }
    if cannot {
        return "cannot_check_here";
    }
    "not_checked_yet"
}

/// The status of `network_id` on this machine, from the last week's
/// outcomes (`status`).
pub(crate) fn status_of(db: &crate::db::PomDb, network_id: &str, verify: bool) -> &'static str {
    let since = now() - STATUS_WINDOW_SECS;
    let recent: Vec<KeptStamp> = visitor::stamps_of(db, network_id, since)
        .unwrap_or_default()
        .into_iter()
        .filter(|kept| kept.checked_at.is_some())
        .collect();
    status(verify, &recent)
}

/// `GET /api/ui/memberships/{id}/verification` - what this machine did for
/// that network: its settings, status, counts and checks, newest first.
pub(crate) async fn verification(
    _auth: crate::auth::ConnectionAuth,
    State(state): State<GatewayState>,
    Path(id): Path<String>,
) -> Response {
    let id = NetworkId::new(id.trim());
    let config = state.auth.read().await.clone();
    let Some(membership) = config.memberships.get(&id) else {
        return (
            axum::http::StatusCode::NOT_FOUND,
            Json(json!({ "reason": "not_a_member", "error": "this machine is not a member of that network" })),
        )
            .into_response();
    };
    let attestations = match crate::registry::get()
        .and_then(|registry| registry.get(&id))
        .and_then(|context| context.admission_parts())
    {
        Some((auth, _)) => auth.read().await.network.metering.visitor_attestations,
        None => membership.network.metering.visitor_attestations,
    };
    let since = now() - super::STAMP_KEEP_SECS;
    let stamps = visitor::stamps_of(&state.database, id.as_str(), since).unwrap_or_default();
    let window: Vec<KeptStamp> = stamps
        .iter()
        .filter(|kept| {
            kept.checked_at
                .is_some_and(|at| at >= now() - STATUS_WINDOW_SECS)
        })
        .cloned()
        .collect();
    let checked =
        |kept: &&KeptStamp| matches!(kept.outcome.as_deref(), Some("pass" | "fail" | "tampered"));
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for kept in &stamps {
        *counts.entry("stamped").or_default() += 1;
        if kept.asked_at.is_some() {
            *counts.entry("asked").or_default() += 1;
        }
        if kept.decoy && kept.asked_at.is_some() {
            *counts.entry("decoys").or_default() += 1;
        }
        if let Some(outcome) = kept.outcome.as_deref() {
            *counts.entry(outcome).or_default() += 1;
        }
    }
    let last_check_at = stamps
        .iter()
        .filter(checked)
        .filter_map(|kept| kept.checked_at)
        .max();
    let checks: Vec<Value> = stamps
        .iter()
        .filter(|kept| kept.asked_at.is_some())
        .take(50)
        .map(|kept| {
            json!({
                "rid": kept.rid,
                "model": kept.model,
                "created_at": kept.created_at,
                "asked_at": kept.asked_at,
                "checked_at": kept.checked_at,
                "outcome": kept.outcome,
                "decoy": kept.decoy,
                "detail": kept.detail.as_deref().and_then(|d| serde_json::from_str::<Value>(d).ok()),
                "reported_at": kept.reported_at,
                "report_note": kept.report_note,
            })
        })
        .collect();
    Json(json!({
        "network_id": id.as_str(),
        "attestations": attestations,
        "verify_answers": membership.verify_answers,
        "asks_per_day": membership.asks_per_day.unwrap_or(super::DEFAULT_ASKS_PER_DAY),
        "status": status(membership.verify_answers, &window),
        "last_check_at": last_check_at,
        "counts": counts,
        "checks": checks,
    }))
    .into_response()
}

/// `GET /api/ui/memberships/verification-work` - what checking costs this
/// machine: checks queued and running, and the re-run time of the last day.
pub(crate) async fn work(
    _auth: crate::auth::ConnectionAuth,
    State(state): State<GatewayState>,
) -> Response {
    let at = now();
    let (checks, rerun_ms) = WORK
        .lock()
        .map(|work| {
            let day: Vec<_> = work.iter().filter(|(when, _)| at - when < 86_400).collect();
            (day.len(), day.iter().map(|(_, ms)| ms).sum::<u64>())
        })
        .unwrap_or((0, 0));
    Json(json!({
        "queued": visitor::queued_count(&state.database).unwrap_or(0),
        "running": CHECKING.load(Ordering::SeqCst),
        "checks_last_day": checks,
        "rerun_ms_last_day": rerun_ms,
    }))
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(outcome: Option<&str>, detail: Value) -> KeptStamp {
        KeptStamp {
            rid: "r".into(),
            network_id: "n".into(),
            entry: "e".into(),
            model: "m".into(),
            stamp: String::new(),
            received: String::new(),
            created_at: 0,
            asked_at: Some(1),
            outcome: outcome.map(str::to_string),
            detail: Some(detail.to_string()),
            checked_at: Some(2),
            decoy: false,
            reported_at: None,
            report_note: None,
        }
    }

    #[test]
    fn the_visible_text_is_read_from_every_answer_shape() {
        let sse = "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"hm\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"Hello\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\" world\"}}]}\n\ndata: [DONE]\n";
        assert_eq!(visible_parts(sse), ("Hello world".into(), "hm".into()));
        let blocking = r#"{"choices":[{"message":{"content":"Hi","reasoning_content":"r"}}]}"#;
        assert_eq!(visible_parts(blocking), ("Hi".into(), "r".into()));
        let anthropic = "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"Yo\"}}\n";
        assert_eq!(visible_parts(anthropic).0, "Yo");
        let anthropic_blocking =
            r#"{"content":[{"type":"thinking","thinking":"t"},{"type":"text","text":"A"}]}"#;
        assert_eq!(visible_parts(anthropic_blocking), ("A".into(), "t".into()));
    }

    #[test]
    fn the_received_text_must_be_the_stamped_output() {
        let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"The sky is blue.\"}}]}\n";
        assert!(bind(sse, "<think>x</think>The sky is blue.").is_ok());
        // The last token may be missing from the head's sequence.
        assert!(bind(sse, "The sky is blue").is_ok());
        assert!(bind(sse, "The sea is green.").is_err());
        // A cut text is held only where the output ends.
        assert!(bind(sse, "The sky is blue and more").is_err());
    }

    #[test]
    fn a_networks_status_follows_its_recent_outcomes() {
        let greedy_fail = json!({ "verdict": { "strength": "certain" } });
        let sampled_fail = json!({ "verdict": { "strength": "likely" } });
        assert_eq!(status(false, &[]), "not_checked_here");
        assert_eq!(status(true, &[]), "not_checked_yet");
        assert_eq!(
            status(true, &[kept(Some("cannot"), json!({}))]),
            "cannot_check_here"
        );
        assert_eq!(status(true, &[kept(Some("pass"), json!({}))]), "verified");
        assert_eq!(status(true, &[kept(Some("fail"), greedy_fail)]), "failing");
        assert_eq!(
            status(true, &[kept(Some("fail"), sampled_fail.clone())]),
            "suspicious"
        );
        let three = vec![kept(Some("fail"), sampled_fail); 3];
        assert_eq!(status(true, &three), "failing");
        // An entry node that does not answer fails even where nothing checks.
        assert_eq!(
            status(false, &[kept(Some("missing"), json!({}))]),
            "failing"
        );
    }

    /// A stamp signed for `visitor` over `material`, kept as `received`.
    fn stamped(db: &crate::db::PomDb, visitor_id: &str, material: &Material) -> KeptStamp {
        let key = ed25519_dalek::SigningKey::from_bytes(&[9; 32]);
        let entry_key = hex::encode(key.verifying_key().as_bytes());
        let tokens = crate::metering_verify::decode_tokens(&material.tokens).unwrap();
        let (prompt, output) = tokens.split_at(material.prompt_len as usize);
        let claims = StampClaims {
            net: "n".into(),
            entry: metering_core::node_id_of_pubkey_hex(&entry_key).unwrap(),
            entry_key,
            visitor: visitor_id.into(),
            rid: material.rid.clone(),
            t: now(),
            model: material.model.clone(),
            engine: "llama.cpp".into(),
            tokens: metering_core::receipt::tokens_digest(prompt, output),
            sampling: stamp::digest(&material.sampling),
            stages: stamp::digest(&material.stages),
            hidden_reasoning: false,
        };
        let token = stamp::sign(&claims, &key).unwrap();
        visitor::keep(db, "n", visitor_id, &token, b"data: {}").unwrap();
        visitor::stamp_by_rid(db, &material.rid).unwrap().unwrap()
    }

    fn material(rid: &str) -> Material {
        Material {
            rid: rid.into(),
            tokens: stamp::encode_tokens(&[1, 2, 3]),
            prompt_len: 2,
            sampling: "{}".into(),
            stages: "[]".into(),
            model: stamp::ModelClaim {
                label: "m".into(),
                identity: "sha256:aa".into(),
            },
            engine: "llama.cpp".into(),
        }
    }

    #[tokio::test]
    async fn material_is_compared_then_dropped_or_queued() {
        let state = crate::gateway::testkit::state_with("visitor", vec![]).await;
        let me = state.network.node_id.clone();
        let db = state.database.clone();
        // A decoy: compared, then dropped.
        let decoy = stamped(&db, &me, &material("r1"));
        visitor::mark_asked(&db, "r1", now(), true).unwrap();
        received_material(
            &state,
            &KeptStamp {
                decoy: true,
                ..decoy
            },
            material("r1"),
        );
        let read = visitor::stamp_by_rid(&db, "r1").unwrap().unwrap();
        assert_eq!(read.outcome.as_deref(), Some("asked"));
        assert!(read.decoy);
        // Checked: queued with its material.
        let checked = stamped(&db, &me, &material("r2"));
        visitor::mark_asked(&db, "r2", now(), false).unwrap();
        received_material(&state, &checked, material("r2"));
        let (queued, text) = visitor::next_queued(&db).unwrap().unwrap();
        assert_eq!(queued.rid, "r2");
        assert_eq!(
            serde_json::from_str::<Material>(&text).unwrap(),
            material("r2")
        );
        // Material that is not what the stamp named.
        let lied = stamped(&db, &me, &material("r3"));
        let mut other = material("r3");
        other.tokens = stamp::encode_tokens(&[1, 2, 4]);
        received_material(&state, &lied, other);
        let read = visitor::stamp_by_rid(&db, "r3").unwrap().unwrap();
        assert_eq!(read.outcome.as_deref(), Some("tampered"));
        // A failure is a network notice.
        let notices = crate::network_journal::read_notices(&db, 0).unwrap();
        assert!(notices.iter().any(|n| n["kind"] == "verification_failed"));
    }

    #[test]
    fn asks_are_spread_around_the_budgets_rate() {
        let gaps: Vec<i64> = (0..4000).map(|_| exp_gap(24)).collect();
        let mean = gaps.iter().sum::<i64>() as f64 / gaps.len() as f64;
        assert!((mean - 3_600.0).abs() < 300.0, "{mean}");
        assert!(gaps.iter().all(|gap| *gap >= 1));
    }
}
