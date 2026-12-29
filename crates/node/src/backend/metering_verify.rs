//! Re-execution for the metering ledger (spec 7 of
//! `docs/superpowers/specs/2026-11-08-gpu-work-metering-design.md`).
//!
//! `node.reexecute` runs on the verifier (the ledger admin, or the machine
//! `metering.verifier` names). Given the head's computed token sequence, the
//! plan's ranges and the wire format of each boundary, it reproduces what
//! every hop up to the audited one received and computed:
//!
//! 1. finds the whole model locally by its catalog name;
//! 2. for each range in plan order, cuts it (a header-only virtual slice when
//!    the engine supports it, else a real slice under the virtual slice
//!    folder), loads it alone, and runs the sequence teacher-forced: token
//!    ids into the first range, the previous range's output into the next;
//! 3. between ranges, applies the boundary's codec
//!    (`wire::decode(wire::encode(..))` with the sending hop's format), so a
//!    lossy f8/i4 boundary feeds the next range exactly what the real hop
//!    decoded (the "decoded" choice of the spec);
//! 4. for the audited hop, gathers the rows at each chunk's positions and
//!    runs the TOPLOC check against the chunk's proof.
//!
//! The work is blocking and slow (loading slices, a prefill of the whole
//! conversation per range): it runs on a blocking thread and answers when
//! done. One re-execution at a time per node.

use crate::gateway::GatewayState;
use metering_core::toploc;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;

/// Chunks checked per re-execution; the ledger picks a random subset.
pub(crate) const MAX_AUDIT_CHUNKS: usize = 32;

pub(crate) fn decode_tokens(b64: &str) -> Result<Vec<i32>, String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| format!("tokens: {e}"))?;
    if bytes.len() % 4 != 0 {
        return Err("tokens: not whole i32 values".into());
    }
    Ok(bytes
        .chunks_exact(4)
        .map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect())
}

static ONE_AT_A_TIME: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

#[derive(Debug, Deserialize)]
pub(crate) struct ReexecuteRequest {
    /// Catalog name of the model (the receipts' `model.id`).
    pub(crate) model: String,
    /// The plan's ranges in order, `[first, last)`.
    pub(crate) ranges: Vec<[u32; 2]>,
    /// Wire format each range sent on (`receipt.wire.out`); the last is unused.
    #[serde(default)]
    pub(crate) wire_out: Vec<String>,
    /// The head's computed sequence, LE i32 in base64 (peer bodies are
    /// capped at 256 KiB, which holds about 48k tokens this way).
    pub(crate) tokens: String,
    /// Index into `ranges` of the audited hop.
    pub(crate) audited: usize,
    /// The audited hop's chunk leaves (`toploc::encode_leaf`), hex.
    pub(crate) chunks: Vec<String>,
    #[serde(default)]
    pub(crate) params: Option<toploc::Params>,
    /// The audited receipt's engine; only llama.cpp re-executes here.
    #[serde(default)]
    pub(crate) engine: Option<String>,
    /// A calibration run (the ledger's `rpc.calibrate`): plugin engines are
    /// re-executed whatever `metering.verify_plugin_engines` says, and both
    /// readings come back in full.
    #[serde(default)]
    pub(crate) calibration: bool,
    /// The audited range ends on the model's output head even when it stops
    /// short of the last layer: a calibration's `skip:N` of the last stage
    /// (the ledger's `calibration_request`), compared like the last stage.
    #[serde(default)]
    pub(crate) output_head: bool,
    /// Validators (validators spec, 4): with `readings`, the request names
    /// the positions of each chunk and carries no proof; the job returns this
    /// node's reading of each chunk (`toploc::Reading`, hex) for the ledger to
    /// compare, never a verdict. Absent: `verdict`, the single verifier's path.
    #[serde(default)]
    pub(crate) mode: Option<String>,
    #[serde(default)]
    pub(crate) positions: Vec<Vec<u32>>,
}

impl ReexecuteRequest {
    pub(crate) fn wants_readings(&self) -> bool {
        self.mode.as_deref() == Some("readings")
    }
}

/// Verdict of one re-execution.
#[derive(Debug, serde::Serialize)]
pub(crate) struct ReexecuteVerdict {
    pub(crate) pass: bool,
    pub(crate) chunks: Vec<toploc::Verdict>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) void: Option<String>,
    /// Calibration: each reading's verdicts (`pieces`, `windows`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) readings: Option<Value>,
}

/// Finished and running jobs, by id. A peer call cannot wait minutes, so
/// `node.reexecute` answers a job id at once and the ledger polls
/// `node.reexecute_status`. Kept for an hour.
fn jobs(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, (std::time::Instant, Option<Value>)>>
{
    static JOBS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, (std::time::Instant, Option<Value>)>>,
    > = std::sync::OnceLock::new();
    JOBS.get_or_init(Default::default)
}

const JOB_TTL: std::time::Duration = std::time::Duration::from_secs(3600);

/// `node.reexecute`: validates, starts the job and answers `{job}`.
pub(crate) async fn reexecute(state: &GatewayState, params: &Value) -> Result<Value, String> {
    let request: ReexecuteRequest =
        serde_json::from_value(params.clone()).map_err(|e| format!("invalid request: {e}"))?;
    validate(&request)?;
    let tokens = decode_tokens(&request.tokens)?;
    if request.wants_readings() && request.engine.as_deref().is_some_and(|e| e != "llama.cpp") {
        return Ok(
            json!({ "job": finished_job(json!(void("validators re-execute llama.cpp work only".into()))) }),
        );
    }
    if let Some(engine) = request.engine.clone().filter(|e| e != "llama.cpp") {
        let enabled = request.calibration
            || crate::metering::context().is_some_and(|ctx| ctx.settings.verify_plugin_engines);
        if !enabled {
            return Ok(json!({ "job": finished_job(json!(void(format!(
                "re-executing {engine} work is off (metering.verify_plugin_engines): its limits catch gross cheating, such as 4 skipped layers of 24, but not one skipped layer, so its work is paid on receipts and challenges"
            )))) }));
        }
        return Ok(json!({ "job": start_plugin_audit(state, engine, request, tokens).await }));
    }
    let found = crate::webui::whole_model_by_label(state, &request.model).await;
    let id = uuid::Uuid::new_v4().simple().to_string();
    {
        let mut jobs = jobs().lock().map_err(|e| e.to_string())?;
        jobs.retain(|_, (at, _)| at.elapsed() < JOB_TTL);
        jobs.insert(id.clone(), (std::time::Instant::now(), None));
    }
    let job = id.clone();
    tokio::spawn(async move {
        let verdict = match found {
            None => json!(void("the verifier does not hold this model".into())),
            Some((model_path, total)) => {
                let _permit = ONE_AT_A_TIME.acquire().await;
                // Beside the serving slice, never in its place (single-network
                // workers spec, decision 9.3): a model that does not fit the
                // free memory voids the sample, and the ledger hands it to
                // another validator.
                let size = std::fs::metadata(&model_path).map(|m| m.len()).unwrap_or(0);
                let system = crate::sysmon::sample().await;
                let free_mb = free_memory_mb(
                    system.ram.available_mb,
                    system
                        .gpus
                        .iter()
                        .map(|g| (g.vram_total_mb, g.vram_used_mb)),
                );
                if let Some(reason) = does_not_fit(size, free_mb) {
                    let verdict = json!(void(reason));
                    if let Ok(mut jobs) = jobs().lock() {
                        jobs.insert(job, (std::time::Instant::now(), Some(verdict)));
                    }
                    return;
                }
                tokio::task::spawn_blocking(move || {
                    json!(run(&request, &tokens, &model_path, total))
                })
                .await
                .unwrap_or_else(|e| json!(void(format!("the re-execution crashed: {e}"))))
            }
        };
        if let Ok(mut jobs) = jobs().lock() {
            jobs.insert(job, (std::time::Instant::now(), Some(verdict)));
        }
    });
    Ok(json!({ "job": id }))
}

/// A re-execution on a plugin engine split in stages (`crate::plugin_metering`):
/// the plugin's audit engines load the stages up to the audited one on this
/// machine, chained through loopback relays that reproduce each boundary's
/// codec (the same `to_network`/`from_network` as the real stage link), and
/// this node asks the audited stage for its rows as prompt pieces of the
/// whole sequence, the protocol its later stage uses.
async fn start_plugin_audit(
    state: &GatewayState,
    code: String,
    request: ReexecuteRequest,
    tokens: Vec<i32>,
) -> String {
    let id = uuid::Uuid::new_v4().simple().to_string();
    if let Ok(mut jobs) = jobs().lock() {
        jobs.insert(id.clone(), (std::time::Instant::now(), None));
    }
    let (job, state) = (id.clone(), state.clone());
    tokio::spawn(async move {
        let _permit = ONE_AT_A_TIME.acquire().await;
        let verdict = match crate::webui::whole_model_by_label(&state, &request.model).await {
            None => void("the verifier does not hold this model".into()),
            Some((model_path, total)) => {
                let total = total.unwrap_or(request.ranges.last().map(|r| r[1]).unwrap_or(0));
                if request.ranges[request.audited][1] >= total {
                    // The serving stage outputs tokens, not rows: nothing to compare.
                    void("the serving stage keeps no proofs".into())
                } else {
                    let audit = StageAudit::new(&state, &code);
                    let verdict = audit.run(&request, &tokens, &model_path, total).await;
                    audit.stop().await;
                    verdict
                }
            }
        };
        if let Ok(mut jobs) = jobs().lock() {
            jobs.insert(job, (std::time::Instant::now(), Some(json!(verdict))));
        }
    });
    id
}

/// How long an audit stage may take to load (a first load builds its pack).
const AUDIT_LOAD: std::time::Duration = std::time::Duration::from_secs(4 * 3600);
/// Tokens per prompt piece sent to the audited stage.
const AUDIT_PIECE: usize = 256;

struct StageAudit {
    plugins: std::sync::Arc<crate::plugins::PluginManager>,
    code: String,
    ids: std::sync::Mutex<Vec<String>>,
}

impl StageAudit {
    fn new(state: &GatewayState, code: &str) -> Self {
        Self {
            plugins: state.plugins.clone(),
            code: code.to_string(),
            ids: Default::default(),
        }
    }

    async fn query(&self, op: &str, params: Value) -> Result<Value, String> {
        self.plugins
            .query_audit(&self.code, op, json!({ "params": params }))
            .await
            .ok_or_else(|| format!("the plugin '{}' did not answer {op}", self.code))
    }

    /// Starts the audit stage `[first, last)` and waits until it serves its
    /// link; `prev` is the loopback port and secret of its earlier stage.
    async fn start_stage(
        &self,
        model_path: &str,
        first: u32,
        last: u32,
        total: u32,
        prev: Option<(u16, String)>,
        context: usize,
    ) -> Result<(u16, String), String> {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let mut node =
            crate::runtime::NodeConfig::from_params(&crate::webui::RuntimeParams::default(), true);
        node.model_path = model_path.to_string();
        node.model_label = std::path::Path::new(model_path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        node.start_layer = first;
        node.end_layer = last - 1;
        node.total_layers = total;
        node.max_sessions = 1;
        node.peer_count = 2;
        node.inference_service = Some(self.code.clone());
        // The audit reads one sequence: a context that just holds it leaves
        // the rest of the card to the engine's expert cache.
        node.n_ctx = (context as u32).next_power_of_two().max(512);
        let link = match &prev {
            None => json!({}),
            Some((port, token)) => json!({ "token": token, "prev_port": port, "max_inflight": 1 }),
        };
        let (gpus, devices) = crate::plugin_engine::node_gpus().await;
        let load = crate::plugin_engine::load_params(&node, &gpus, &devices, Some(&link));
        let started = self
            .query("engine.audit.start", json!({ "id": id, "load": load }))
            .await?;
        if started["status"] != "accepted" {
            return Err(started["error"]
                .as_str()
                .unwrap_or("the audit engine was refused")
                .to_string());
        }
        self.ids.lock().map_err(|e| e.to_string())?.push(id.clone());
        let deadline = std::time::Instant::now() + AUDIT_LOAD;
        loop {
            let status = self
                .query("engine.audit.status", json!({ "id": id }))
                .await?;
            match status["status"]["state"].as_str() {
                Some("ready") => {
                    let port = status["link"]["port"]
                        .as_u64()
                        .and_then(|p| u16::try_from(p).ok());
                    let token = status["link"]["token"].as_str().map(str::to_string);
                    if let (Some(port), Some(token)) = (port, token) {
                        return Ok((port, token));
                    }
                }
                Some("error") => {
                    return Err(status["status"]["detail"]
                        .as_str()
                        .unwrap_or("the audit stage failed")
                        .to_string())
                }
                _ => {}
            }
            if std::time::Instant::now() > deadline {
                return Err("the audit stage did not load in time".into());
            }
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        }
    }

    async fn run(
        &self,
        r: &ReexecuteRequest,
        tokens: &[i32],
        model_path: &str,
        total: u32,
    ) -> ReexecuteVerdict {
        let mut prev: Option<(u16, String)> = None;
        for (index, [first, last]) in r.ranges.iter().copied().enumerate().take(r.audited + 1) {
            // A later audit stage reaches its earlier one through a relay that
            // reproduces the boundary's codec.
            let link = match prev.take() {
                None => None,
                Some((port, token)) => {
                    let dtype = r
                        .wire_out
                        .get(index - 1)
                        .map(String::as_str)
                        .unwrap_or("f16");
                    let dtype =
                        crate::wire::WireDtype::parse(dtype).unwrap_or(crate::wire::WireDtype::F16);
                    match codec_relay(port, dtype).await {
                        Ok(relay_port) => Some((relay_port, token)),
                        Err(e) => return void(format!("relay: {e}")),
                    }
                }
            };
            match self
                .start_stage(model_path, first, last, total, link, tokens.len() + 64)
                .await
            {
                Ok(served) => prev = Some(served),
                Err(e) => return void(format!("audit stage {first}..{last}: {e}")),
            }
        }
        let Some((port, token)) = prev else {
            return void("no audit stage".into());
        };
        let params = r.params.unwrap_or_default();
        // A stage answers a prompt piece with its prompt rows and a verify
        // window with its window rows, two different tensors (Strata's window
        // rows carry the hyper-connection streams). The stage proved whichever
        // its later stage asked for - some engines read a prompt as windows -
        // so both are read and the sample passes when every chunk matches one
        // of them.
        let pieces = match prompt_rows(port, &token, tokens).await {
            Ok((rows, width)) => check_chunks(&rows, width, &r.chunks, &params),
            Err(e) => return void(format!("reading the audited stage: {e}")),
        };
        if pieces.pass && !r.calibration {
            return pieces;
        }
        match window_rows(port, &token, tokens).await {
            Ok((rows, width)) => {
                let windows = check_chunks(&rows, width, &r.chunks, &params);
                let readings = r
                    .calibration
                    .then(|| json!({ "pieces": pieces.chunks, "windows": windows.chunks }));
                let mut verdict = either_layout(pieces, windows);
                verdict.readings = readings;
                verdict
            }
            Err(_) => pieces,
        }
    }

    async fn stop(&self) {
        let ids = std::mem::take(&mut *self.ids.lock().unwrap_or_else(|p| p.into_inner()));
        for id in ids {
            let _ = self.query("engine.audit.stop", json!({ "id": id })).await;
        }
    }
}

/// A loopback relay between a later audit stage and the earlier one at
/// `prev_port`: requests pass as they are, tensor answers cross the wire's
/// codec in `dtype`. Returns the port the later stage connects to.
async fn codec_relay(prev_port: u16, dtype: crate::wire::WireDtype) -> Result<u16, String> {
    use crate::plugin_stage_link::{from_network, read_frame, to_network, write_frame};
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    tokio::spawn(async move {
        let Ok((mut later, _)) = listener.accept().await else {
            return;
        };
        let Ok(mut earlier) = tokio::net::TcpStream::connect(("127.0.0.1", prev_port)).await else {
            return;
        };
        loop {
            let Ok(Some(request)) = read_frame(&mut later).await else {
                break;
            };
            if write_frame(&mut earlier, &request).await.is_err() {
                break;
            }
            let Ok(Some(answer)) = read_frame(&mut earlier).await else {
                break;
            };
            let answer = match to_network(answer.clone(), dtype).and_then(|net| from_network(&net))
            {
                Ok(decoded) => decoded,
                Err(_) => answer,
            };
            if write_frame(&mut later, &answer).await.is_err() {
                break;
            }
        }
    });
    Ok(port)
}

/// The audited stage's rows for the whole sequence: hello with its secret,
/// a new session, then prompt pieces. Returns the rows and their width.
async fn prompt_rows(port: u16, token: &str, tokens: &[i32]) -> Result<(Vec<f32>, usize), String> {
    use crate::plugin_stage_link::{read_frame, write_frame};
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .map_err(|e| e.to_string())?;
    let call = |payload: Vec<u8>| {
        let mut frame = vec![1u8];
        frame.extend(payload);
        frame
    };
    let mut hello = vec![b'H'];
    hello.extend(token.as_bytes());
    write_frame(&mut stream, &call(hello))
        .await
        .map_err(|e| e.to_string())?;
    let answer = read_frame(&mut stream)
        .await
        .map_err(|e| e.to_string())?
        .ok_or("no hello")?;
    let Some((_, width)) = crate::plugin_metering::hello_floats(&answer) else {
        return Err("the audited stage refused the hello".into());
    };
    write_frame(&mut stream, &call(vec![b'Z']))
        .await
        .map_err(|e| e.to_string())?;
    read_frame(&mut stream)
        .await
        .map_err(|e| e.to_string())?
        .ok_or("no answer to the reset")?;
    let mut rows = Vec::with_capacity(tokens.len() * width);
    for (index, piece) in tokens.chunks(AUDIT_PIECE).enumerate() {
        let mut p = vec![b'P'];
        p.extend(((index * AUDIT_PIECE) as i64).to_le_bytes());
        p.extend((piece.len() as u32).to_le_bytes());
        for t in piece {
            p.extend((*t as i64).to_le_bytes());
        }
        p.push(0);
        write_frame(&mut stream, &call(p))
            .await
            .map_err(|e| e.to_string())?;
        let answer = read_frame(&mut stream)
            .await
            .map_err(|e| e.to_string())?
            .ok_or("no rows")?;
        let values =
            crate::plugin_metering::answer_rows(&answer).ok_or("an answer without rows")?;
        if values.len() != piece.len() * width {
            return Err("an answer of the wrong size".into());
        }
        rows.extend(values);
    }
    Ok((rows, width))
}

/// Tokens per verify window when the sequence is read as windows.
const AUDIT_WINDOW: usize = 4;

/// The audited stage's window rows for the whole sequence: hello, a new
/// session, then verify windows each committed whole. Returns the rows and
/// their width.
async fn window_rows(port: u16, token: &str, tokens: &[i32]) -> Result<(Vec<f32>, usize), String> {
    use crate::plugin_stage_link::{read_frame, write_frame};
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .map_err(|e| e.to_string())?;
    let call = |payload: Vec<u8>| {
        let mut frame = vec![1u8];
        frame.extend(payload);
        frame
    };
    let mut hello = vec![b'H'];
    hello.extend(token.as_bytes());
    write_frame(&mut stream, &call(hello))
        .await
        .map_err(|e| e.to_string())?;
    let answer = read_frame(&mut stream)
        .await
        .map_err(|e| e.to_string())?
        .ok_or("no hello")?;
    let Some((width, prompt_width)) = crate::plugin_metering::hello_floats(&answer) else {
        return Err("the audited stage refused the hello".into());
    };
    write_frame(&mut stream, &call(vec![b'Z']))
        .await
        .map_err(|e| e.to_string())?;
    read_frame(&mut stream)
        .await
        .map_err(|e| e.to_string())?
        .ok_or("no answer to the reset")?;
    let mut rows = Vec::with_capacity(tokens.len() * width);
    // The stage proves only the prompt part of each window row
    // (`plugin_metering::prompt_part`): keep the same part here.
    let keep = if width > prompt_width && prompt_width > 0 {
        prompt_width
    } else {
        width
    };
    for (index, window) in tokens.chunks(AUDIT_WINDOW).enumerate() {
        let mut w = vec![b'W'];
        w.extend(((index * AUDIT_WINDOW) as i64).to_le_bytes());
        w.extend((window.len() as u32).to_le_bytes());
        for t in window {
            w.extend(t.to_le_bytes());
        }
        write_frame(&mut stream, &call(w))
            .await
            .map_err(|e| e.to_string())?;
        let answer = read_frame(&mut stream)
            .await
            .map_err(|e| e.to_string())?
            .ok_or("no rows")?;
        let values =
            crate::plugin_metering::answer_rows(&answer).ok_or("a window answer without rows")?;
        if values.len() != window.len() * width {
            return Err("a window answer of the wrong size".into());
        }
        rows.extend(
            values
                .chunks_exact(width)
                .flat_map(|row| row[..keep].iter().copied()),
        );
        let mut c = vec![b'C'];
        c.extend((window.len() as u32).to_le_bytes());
        write_frame(&mut stream, &call(c))
            .await
            .map_err(|e| e.to_string())?;
        read_frame(&mut stream)
            .await
            .map_err(|e| e.to_string())?
            .ok_or("no answer to the commit")?;
    }
    Ok((rows, keep))
}

/// A job that is already decided.
fn finished_job(verdict: Value) -> String {
    let id = uuid::Uuid::new_v4().simple().to_string();
    if let Ok(mut jobs) = jobs().lock() {
        jobs.insert(id.clone(), (std::time::Instant::now(), Some(verdict)));
    }
    id
}

/// `node.reexecute_status`: `{done: false}` while it runs, else the verdict.
pub(crate) fn reexecute_status(params: &Value) -> Result<Value, String> {
    let id = params["job"].as_str().ok_or("job is required")?;
    let jobs = jobs().lock().map_err(|e| e.to_string())?;
    match jobs.get(id) {
        None => Ok(json!({ "done": true, "verdict": void("unknown job".into()) })),
        Some((_, None)) => Ok(json!({ "done": false })),
        Some((_, Some(verdict))) => Ok(json!({ "done": true, "verdict": verdict })),
    }
}

fn validate(r: &ReexecuteRequest) -> Result<(), String> {
    if r.ranges.is_empty() || r.audited >= r.ranges.len() {
        return Err("the audited hop is not in the plan".into());
    }
    if r.tokens.is_empty() {
        return Err("no tokens to re-execute".into());
    }
    if r.wants_readings() {
        // A validator never sees the proofs it is held against.
        if !r.chunks.is_empty() {
            return Err("a request for readings carries no proofs".into());
        }
        if r.positions.is_empty() || r.positions.len() > MAX_AUDIT_CHUNKS {
            return Err("a request for readings names between 1 and the most chunks".into());
        }
        if r.positions.iter().any(|p| p.is_empty() || p.len() > 4096) {
            return Err("a chunk names no position or too many".into());
        }
        return check_plan(r);
    }
    if r.chunks.len() > MAX_AUDIT_CHUNKS {
        return Err("too many chunks for one re-execution".into());
    }
    if r.chunks.is_empty() {
        return Err("no chunks to check".into());
    }
    check_plan(r)
}

fn check_plan(r: &ReexecuteRequest) -> Result<(), String> {
    for pair in r.ranges.windows(2) {
        if pair[0][1] != pair[1][0] {
            return Err("the plan's ranges are not contiguous".into());
        }
    }
    if r.ranges[0][0] != 0 || r.ranges.iter().any(|[a, b]| a >= b) {
        return Err("the plan does not start at layer 0".into());
    }
    Ok(())
}

/// The rows of `output` (width `width`) at `positions`, flattened.
pub(crate) fn rows_at(output: &[f32], width: usize, positions: &[u32]) -> Option<Vec<f32>> {
    let mut rows = Vec::with_capacity(positions.len() * width);
    for p in positions {
        let start = *p as usize * width;
        rows.extend_from_slice(output.get(start..start + width)?);
    }
    Some(rows)
}

/// A validator's readings of the audited hop's chunks (named by their
/// positions) from its recomputed output, hex, in the verdict's `readings`.
pub(crate) fn read_chunks(
    output: &[f32],
    width: usize,
    positions: &[Vec<u32>],
    params: &toploc::Params,
) -> ReexecuteVerdict {
    let mut readings = Vec::with_capacity(positions.len());
    for chunk in positions {
        let Some(rows) = rows_at(output, width, chunk) else {
            return void("a chunk names positions past the sequence".into());
        };
        match toploc::read_chunk(&rows, params.k) {
            Ok(reading) => readings.push(hex::encode(reading.encode())),
            Err(e) => return void(format!("a chunk cannot be read: {e}")),
        }
    }
    ReexecuteVerdict {
        pass: false,
        chunks: Vec::new(),
        void: None,
        readings: Some(json!(readings)),
    }
}

/// Checks the audited hop's chunks against its recomputed output.
pub(crate) fn check_chunks(
    output: &[f32],
    width: usize,
    chunks: &[String],
    params: &toploc::Params,
) -> ReexecuteVerdict {
    let mut verdicts = Vec::with_capacity(chunks.len());
    for chunk in chunks {
        let Ok(leaf) = hex::decode(chunk) else {
            return failed("a chunk is not hex", verdicts);
        };
        let Ok((positions, proof)) = toploc::decode_leaf(&leaf) else {
            return failed("a chunk is malformed", verdicts);
        };
        let Some(rows) = rows_at(output, width, &positions) else {
            let last = positions.iter().max().copied().unwrap_or(0);
            return failed(
                &format!(
                    "a chunk names positions past the sequence (position {last}, {} rows of {width})",
                    output.len() / width.max(1)
                ),
                verdicts,
            );
        };
        match toploc::check_chunk(proof, &rows, params) {
            Ok(v) => verdicts.push(v),
            Err(e) => return failed(&format!("a proof does not open: {e}"), verdicts),
        }
    }
    ReexecuteVerdict {
        pass: verdicts.iter().all(|v| v.pass),
        chunks: verdicts,
        void: None,
        readings: None,
    }
}

/// Chunk by chunk, the better of two readings of the sequence: a chunk
/// passes when it matches either. A structural failure in one reading (a
/// proof that does not open) fails the chunk in that reading only.
pub(crate) fn either_layout(a: ReexecuteVerdict, b: ReexecuteVerdict) -> ReexecuteVerdict {
    let n = a.chunks.len().max(b.chunks.len());
    let mut chunks = Vec::with_capacity(n);
    for i in 0..n {
        let pick = match (a.chunks.get(i), b.chunks.get(i)) {
            (Some(x), Some(y)) => {
                if x.pass || (!y.pass && x.exp_mismatches <= y.exp_mismatches) {
                    x.clone()
                } else {
                    y.clone()
                }
            }
            (Some(x), None) => x.clone(),
            (None, Some(y)) => y.clone(),
            (None, None) => unreachable!(),
        };
        chunks.push(pick);
    }
    let complete = chunks.len() == n && n > 0 && (a.chunks.len() == n || b.chunks.len() == n);
    ReexecuteVerdict {
        pass: complete && chunks.iter().all(|c| c.pass),
        chunks,
        void: None,
        readings: None,
    }
}

/// A proof that does not open, or names rows that do not exist, is the
/// node's fault: a failed sample, not a void one.
fn failed(reason: &str, chunks: Vec<toploc::Verdict>) -> ReexecuteVerdict {
    tracing::warn!("metering re-execution: {reason}");
    ReexecuteVerdict {
        pass: false,
        chunks,
        void: None,
        readings: None,
    }
}

/// The memory a re-execution may take now: free RAM plus free VRAM, in MiB.
fn free_memory_mb(
    ram_available_mb: f64,
    gpus: impl Iterator<Item = (Option<f64>, Option<f64>)>,
) -> f64 {
    let vram: f64 = gpus
        .filter_map(|(total, used)| Some((total? - used.unwrap_or(0.0)).max(0.0)))
        .sum();
    ram_available_mb.max(0.0) + vram
}

/// Why a model of `bytes` cannot be re-run now, when it does not fit the
/// free memory (with a tenth of headroom for the KV cache and buffers).
fn does_not_fit(bytes: u64, free_mb: f64) -> Option<String> {
    let needed_mb = bytes as f64 / 1_048_576.0 * 1.1;
    (needed_mb > free_mb).then(|| {
        format!(
            "does_not_fit: the model needs about {needed_mb:.0} MiB and {free_mb:.0} MiB are free beside what this machine serves"
        )
    })
}

fn void(reason: String) -> ReexecuteVerdict {
    tracing::warn!("metering re-execution void: {reason}");
    ReexecuteVerdict {
        pass: false,
        chunks: vec![],
        void: Some(reason),
        readings: None,
    }
}

fn run(
    r: &ReexecuteRequest,
    tokens: &[i32],
    model_path: &str,
    total: Option<u32>,
) -> ReexecuteVerdict {
    let params = r.params.unwrap_or_default();
    let total = total.unwrap_or(r.ranges.last().map(|x| x[1]).unwrap_or(0));
    let mut input: Option<(Vec<f32>, usize)> = None;
    for (index, [first, last]) in r.ranges.iter().copied().enumerate().take(r.audited + 1) {
        let is_first = first == 0;
        let is_last = last >= total || (index == r.audited && r.output_head);
        let out = match run_range(
            model_path,
            first,
            last,
            total,
            is_first,
            is_last,
            tokens,
            input.take(),
            None,
        ) {
            Ok(out) => out,
            Err(e) => return void(format!("range {first}..{last}: {e}")),
        };
        if index == r.audited {
            if r.wants_readings() {
                return read_chunks(&out.0, out.1, &r.positions, &params);
            }
            return check_chunks(&out.0, out.1, &r.chunks, &params);
        }
        // The boundary's codec: what the next hop really decoded.
        let dtype = r.wire_out.get(index).map(String::as_str).unwrap_or("f16");
        match roundtrip(&out.0, out.1, dtype) {
            Ok(values) => input = Some((values, out.1)),
            Err(e) => return void(format!("codec {dtype}: {e}")),
        }
    }
    void("the audited hop was not reached".into())
}

/// `wire::decode(wire::encode(values))` with `dtype`.
pub(crate) fn roundtrip(values: &[f32], width: usize, dtype: &str) -> anyhow::Result<Vec<f32>> {
    let dtype = crate::wire::WireDtype::parse(dtype).map_err(|e| anyhow::anyhow!("{e}"))?;
    let rows = values.len() / width.max(1);
    let bytes = crate::wire::encode(&json!({}), Some((values, vec![rows, width])), dtype)?;
    match crate::wire::decode(&bytes)? {
        (_, Some((decoded, _))) => Ok(decoded),
        _ => anyhow::bail!("the frame lost its tensor"),
    }
}

/// Positions per decode when re-running the last range: each one also outputs
/// its logits (vocabulary-wide), so the chunk stays small.
const TAIL_CHUNK: usize = 64;

/// What the last range hands visitor verification's re-run
/// (`attestation::rerun`): the loaded engine once, before decoding (its
/// vocabulary), then the logits of each position, by absolute position.
pub(crate) trait LogitsSink {
    fn start(&mut self, engine: &crate::llm::LlmEngine);
    fn logits(&mut self, position: usize, logits: &[f32]);
}

/// Cuts `[first, last)` of the model, loads it alone, runs the sequence and
/// returns the range's output rows and width: the residual it hands on, or for
/// the last range its post-norm rows. With `logits`, the last range hands
/// every position's logits to it instead and returns no rows.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_range(
    model_path: &str,
    first: u32,
    last: u32,
    total: u32,
    is_first: bool,
    is_last: bool,
    tokens: &[i32],
    input: Option<(Vec<f32>, usize)>,
    mut logits: Option<&mut dyn LogitsSink>,
) -> anyhow::Result<(Vec<f32>, usize)> {
    let dir = crate::plan::virtual_slice_dir().join("metering");
    std::fs::create_dir_all(&dir)?;
    let whole = first == 0 && last >= total;
    let slice: PathBuf = if whole {
        PathBuf::from(model_path)
    } else {
        let dst = dir.join(format!("audit-{first}-{last}.gguf"));
        let end_inclusive = last - 1;
        if crate::plan::virtual_slices_enabled() {
            crate::splitter::write_virtual_slice(
                std::path::Path::new(model_path),
                &dst,
                first,
                end_inclusive,
                is_first,
                is_last,
            )?;
        } else if !dst.exists() {
            crate::splitter::split(
                std::path::Path::new(model_path),
                &dst,
                first,
                end_inclusive,
                is_first,
                is_last,
                |_| {},
            )?;
        }
        dst
    };
    let mut node =
        crate::runtime::NodeConfig::from_params(&crate::webui::RuntimeParams::default(), true);
    node.model_path = slice.to_string_lossy().into_owned();
    node.start_layer = first;
    node.end_layer = last - 1;
    node.total_layers = total;
    node.max_sessions = 1;
    node.n_ctx = (tokens.len() as u32 + 64).next_power_of_two().max(512);
    node.mtp_enabled = false;
    node.speculative_decoding_enabled = false;
    node.peer_count = 2;
    // The last range is proved by its post-norm rows (llama.cpp's embeddings
    // output, as the serving stage does, `InferState::meter_tail_ready`), the
    // others by the residual they hand on (the capture callback).
    let engine_cfg = crate::runtime::engine_config_from_node(&node, !is_last)?;
    let cache = crate::llm::ModelCache::new();
    let mut engine =
        crate::llm::LlmEngine::load_with_cache(&node.model_path, &engine_cfg, &cache, false)?;
    let width = engine.n_embd;
    let mut batch = engine_cfg.n_batch.max(1) as usize;
    let wants_logits = is_last && logits.is_some();
    if wants_logits {
        batch = batch.min(TAIL_CHUNK);
        if let Some(sink) = logits.as_mut() {
            sink.start(&engine);
        }
    } else if is_last {
        if let Err(error) = engine.set_output_embeddings(true) {
            engine.unload();
            return Err(error);
        }
        // Every position outputs its logits too: small chunks keep that buffer small.
        batch = batch.min(TAIL_CHUNK);
    }
    let mut rows_of =
        |engine: &crate::llm::LlmEngine, start: usize, n: usize| -> anyhow::Result<Vec<f32>> {
            if let Some(sink) = logits.as_mut().filter(|_| is_last) {
                for j in 0..n {
                    sink.logits(start + j, engine.logits_ith(j as i32));
                }
                Ok(Vec::new())
            } else if is_last {
                engine.output_embeddings(&(0..n as i32).collect::<Vec<_>>())
            } else {
                Ok(engine.take_residual(n)?.values)
            }
        };
    let mut output = Vec::with_capacity(tokens.len() * width);
    let result = (|| -> anyhow::Result<()> {
        match &input {
            None => {
                for (i, chunk) in tokens.chunks(batch).enumerate() {
                    engine.decode_tokens(chunk, (i * batch) as u32, 0, is_last)?;
                    output.extend(rows_of(&engine, i * batch, chunk.len())?);
                }
            }
            Some((hidden, in_width)) => {
                let rows = hidden.len() / in_width.max(&1);
                for start in (0..rows).step_by(batch) {
                    let n = batch.min(rows - start);
                    let slice = &hidden[start * in_width..(start + n) * in_width];
                    let shape = vec![n, *in_width];
                    let ids = &tokens[start.min(tokens.len())..(start + n).min(tokens.len())];
                    engine.decode_hidden_with_positions(
                        slice,
                        &shape,
                        n,
                        start as u32,
                        0,
                        is_last,
                        Some(ids),
                        None,
                    )?;
                    output.extend(rows_of(&engine, start, n)?);
                }
            }
        }
        Ok(())
    })();
    engine.unload();
    result?;
    Ok((output, width))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(chunks: Vec<String>) -> ReexecuteRequest {
        ReexecuteRequest {
            model: "m".into(),
            ranges: vec![[0, 10], [10, 20]],
            wire_out: vec!["f8".into()],
            tokens: "AQAAAAIAAAA=".into(),
            audited: 1,
            chunks,
            params: None,
            engine: None,
            calibration: false,
            output_head: false,
            mode: None,
            positions: Vec::new(),
        }
    }

    /// A fake audited stage: answers the hello, the reset and each prompt
    /// piece with rows that are the token id repeated `width` times.
    async fn fake_stage(width: u32) -> u16 {
        use crate::plugin_stage_link::{read_frame, write_frame};
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            while let Ok(Some(frame)) = read_frame(&mut s).await {
                let answer = match frame[1] {
                    b'H' => {
                        let mut a = vec![1u8, 0];
                        for v in [0u32, 10, width, width, 1] {
                            a.extend(v.to_le_bytes());
                        }
                        a
                    }
                    b'W' => {
                        let n = u32::from_le_bytes(frame[10..14].try_into().unwrap()) as usize;
                        let mut a = vec![2u8];
                        a.extend(1u32.to_le_bytes());
                        a.push(0);
                        for i in 0..n {
                            let t = i32::from_le_bytes(
                                frame[14 + 4 * i..18 + 4 * i].try_into().unwrap(),
                            ) as f32;
                            for _ in 0..width {
                                a.extend((-t).to_le_bytes());
                            }
                        }
                        a
                    }
                    b'P' => {
                        let n = u32::from_le_bytes(frame[10..14].try_into().unwrap()) as usize;
                        let mut a = vec![2u8];
                        a.extend(1u32.to_le_bytes());
                        a.push(0);
                        for i in 0..n {
                            let t = i64::from_le_bytes(
                                frame[14 + 8 * i..22 + 8 * i].try_into().unwrap(),
                            ) as f32;
                            for _ in 0..width {
                                a.extend(t.to_le_bytes());
                            }
                        }
                        a
                    }
                    _ => vec![1u8, 0],
                };
                write_frame(&mut s, &answer).await.unwrap();
            }
        });
        port
    }

    #[tokio::test]
    async fn the_audited_stage_is_read_as_prompt_pieces_of_the_whole_sequence() {
        let port = fake_stage(4).await;
        let tokens: Vec<i32> = (0..300).collect();
        let (rows, width) = prompt_rows(port, "secret", &tokens).await.unwrap();
        assert_eq!(width, 4);
        assert_eq!(rows.len(), 300 * 4);
        assert_eq!(rows[299 * 4], 299.0);
    }

    #[test]
    fn a_chunk_passes_when_either_reading_matches() {
        let v = |pass: bool, m: u32| toploc::Verdict {
            exp_mismatches: m,
            mant_err_mean: 1.0,
            mant_err_median: 1.0,
            pass,
        };
        let a = ReexecuteVerdict {
            pass: false,
            chunks: vec![v(true, 3), v(false, 90)],
            void: None,
            readings: None,
        };
        let b = ReexecuteVerdict {
            pass: false,
            chunks: vec![v(false, 100), v(true, 10)],
            void: None,
            readings: None,
        };
        let both = either_layout(a, b);
        assert!(both.pass);
        let a = ReexecuteVerdict {
            pass: false,
            chunks: vec![v(true, 3), v(false, 90)],
            void: None,
            readings: None,
        };
        let b = ReexecuteVerdict {
            pass: false,
            chunks: vec![v(false, 100), v(false, 80)],
            void: None,
            readings: None,
        };
        let neither = either_layout(a, b);
        assert!(!neither.pass);
        assert_eq!(neither.chunks[1].exp_mismatches, 80);
    }

    #[tokio::test]
    async fn the_audited_stage_is_read_as_committed_windows_too() {
        let port = fake_stage(4).await;
        let tokens: Vec<i32> = (0..10).collect();
        let (rows, width) = window_rows(port, "secret", &tokens).await.unwrap();
        assert_eq!((rows.len(), width), (40, 4));
        assert_eq!(rows[9 * 4], -9.0);
    }

    #[tokio::test]
    async fn the_codec_relay_hands_the_later_stage_what_the_wire_delivers() {
        let port = fake_stage(64).await;
        let relay = codec_relay(port, crate::wire::WireDtype::F8).await.unwrap();
        let tokens: Vec<i32> = vec![3, 301, 7];
        let (through, _) = prompt_rows(relay, "secret", &tokens).await.unwrap();
        // f8 cannot hold 301 exactly; the relay answers what the wire delivers.
        let direct: Vec<f32> = tokens
            .iter()
            .flat_map(|t| std::iter::repeat(*t as f32).take(64))
            .collect();
        let expected = roundtrip(&direct, 64 * 3, "f8").unwrap();
        assert_eq!(through, expected);
    }

    #[test]
    fn requests_with_a_broken_plan_are_refused() {
        assert!(validate(&request(vec!["00".into()])).is_ok());
        let mut r = request(vec!["00".into()]);
        r.ranges = vec![[0, 10], [11, 20]];
        assert!(validate(&r).is_err());
        let mut r = request(vec!["00".into()]);
        r.audited = 2;
        assert!(validate(&r).is_err());
        assert!(validate(&request(vec![])).is_err());
        assert!(validate(&request(vec!["00".into(); MAX_AUDIT_CHUNKS + 1])).is_err());
        assert_eq!(decode_tokens("AQAAAAIAAAA=").unwrap(), vec![1, 2]);
        assert!(decode_tokens("AQA=").is_err());
    }

    fn hidden(rows: usize, width: usize, seed: u32) -> Vec<f32> {
        (0..rows * width)
            .map(|i| {
                (((i as u32).wrapping_mul(2654435761) ^ seed.wrapping_mul(0x9E37_79B9)) >> 8
                    & 0xffff) as f32
                    / 3000.0
                    - 10.0
            })
            .collect()
    }

    fn leaf(output: &[f32], width: usize, positions: &[u32]) -> String {
        let rows = rows_at(output, width, positions).unwrap();
        hex::encode(toploc::encode_leaf(
            positions,
            &toploc::prove_chunk(&rows, 128).unwrap(),
        ))
    }

    #[test]
    fn an_honest_recomputation_passes_and_another_fails() {
        let width = 256;
        let real = hidden(40, width, 1);
        let positions: Vec<u32> = (0..32).collect();
        let chunks = vec![
            leaf(&real, width, &positions),
            leaf(&real, width, &[32, 33, 35]),
        ];
        let params = toploc::Params::default();
        assert!(check_chunks(&real, width, &chunks, &params).pass);
        // Small numeric noise of another GPU still passes.
        let noisy: Vec<f32> = real.iter().map(|v| v * 1.001).collect();
        assert!(check_chunks(&noisy, width, &chunks, &params).pass);
        // Another computation fails, and is a failure, not void.
        let verdict = check_chunks(&hidden(40, width, 99), width, &chunks, &params);
        assert!(!verdict.pass && verdict.void.is_none());
    }

    #[test]
    fn a_chunk_past_the_sequence_or_malformed_fails() {
        let width = 256;
        let real = hidden(4, width, 1);
        let params = toploc::Params::default();
        let past = hex::encode(toploc::encode_leaf(&[9], &[0xff, 0xd9, 0, 1]));
        assert!(!check_chunks(&real, width, &[past], &params).pass);
        assert!(!check_chunks(&real, width, &["zz".into()], &params).pass);
    }

    #[test]
    fn a_lossy_boundary_round_trip_is_what_the_receiver_decodes() {
        let width = 128;
        let values = hidden(3, width, 5);
        for dtype in ["f16", "f8", "i4g64"] {
            let ours = roundtrip(&values, width, dtype).unwrap();
            let wire = crate::wire::WireDtype::parse(dtype).unwrap();
            let bytes =
                crate::wire::encode(&json!({"x": 1}), Some((&values, vec![3, width])), wire)
                    .unwrap();
            let (_, Some((theirs, _))) = crate::wire::decode(&bytes).unwrap() else {
                panic!()
            };
            assert_eq!(ours, theirs, "{dtype}");
        }
    }

    #[test]
    fn a_validator_returns_readings_and_never_takes_proofs() {
        let params = toploc::Params::for_engine("llama.cpp");
        let width = 256;
        let output: Vec<f32> = (0..40 * width)
            .map(|i| ((i * 7919) % 1009) as f32 / 37.0 - 13.0)
            .collect();
        let positions = vec![(0..32).collect::<Vec<u32>>(), (32..40).collect()];
        let v = read_chunks(&output, width, &positions, &params);
        let readings: Vec<String> = serde_json::from_value(v.readings.clone().unwrap()).unwrap();
        assert_eq!(readings.len(), 2);
        // The reading checks the proof of the same rows as the rows themselves do.
        let rows = rows_at(&output, width, &positions[0]).unwrap();
        let proof = toploc::prove_chunk(&rows, params.k).unwrap();
        let reading = toploc::Reading::decode(&hex::decode(&readings[0]).unwrap()).unwrap();
        assert_eq!(
            toploc::check_reading(&proof, &reading, &params).unwrap(),
            toploc::check_chunk(&proof, &rows, &params).unwrap()
        );
        // Positions past the sequence leave the job void.
        assert!(read_chunks(&output, width, &[vec![99]], &params)
            .void
            .is_some());
        // A request for readings that carries proofs is refused.
        let mut r = request(vec!["00".into()]);
        r.mode = Some("readings".into());
        r.positions = positions;
        assert!(validate(&r).is_err());
        r.chunks.clear();
        assert!(validate(&r).is_ok());
    }
}

#[cfg(test)]
mod fits_tests {
    #[test]
    fn a_reexecution_runs_only_in_the_free_memory() {
        let free = super::free_memory_mb(
            4096.0,
            [(Some(16384.0), Some(12288.0)), (None, None)].into_iter(),
        );
        assert_eq!(free, 8192.0);
        assert!(super::does_not_fit(6 << 30, free).is_none());
        assert!(super::does_not_fit(8 << 30, free)
            .unwrap()
            .starts_with("does_not_fit"));
    }
}
