//! Capture and transport process for the logs of a deployment.
//!
//! This module is deliberately independent of the inference tunnel. The
//! `tracing` layer only uses `try_send` on a bounded queue; the writer and the
//! p2p send live in their own tasks and may lose lines when they are busy.

use crate::network::Network;
use crate::p2p::Codec;
use crate::p2p::EndpointId;
use anyhow::Result;
use arc_swap::ArcSwap;
use async_trait::async_trait;
use futures::prelude::*;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, RwLock as TokioRwLock};
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::{Context, Layer};

pub const CLUSTER_LOGS_PROTOCOL: &str = "/pom/cluster-logs/1.0.0";
/// Target of the process-log path's own messages. The capture skips it: a
/// line about delivering the log must never become a line to deliver.
const CLUSTER_LOGS_QUIET_TARGET: &str = "pom::cluster_logs";
/// Target of the lines about remote memberships, and name of the span the
/// per-membership router runs in (`gateway::membership_dispatch`). Neither is
/// captured: memberships are the local operator's alone, never the own
/// network's admins' (spec 2026-11-28, decision 10, plan task 5.5).
pub(crate) const MEMBERSHIP_TARGET: &str = "pom::membership";
pub(crate) const MEMBERSHIP_SPAN: &str = "membership";
pub const LOG_CAPTURE_QUEUE_CAPACITY: usize = 1024;
pub const LOG_TRANSPORT_QUEUE_CAPACITY: usize = 32;
pub const LOG_BATCH_MAX_ENTRIES: usize = 64;
pub const LOG_BATCH_INTERVAL: Duration = Duration::from_millis(100);
const MAX_LOG_PAYLOAD_BYTES: usize = 256 * 1024;
/// Batches waiting for the logs plugin on an admin. Past it, a batch is
/// dropped and counted instead of holding the transport up.
const LOG_PLUGIN_QUEUE_CAPACITY: usize = 256;
/// Lines the admin keeps in memory for the cluster console, with or without
/// the logs plugin. The plugin keeps the history; this is the live tail.
pub const CONSOLE_LINES: usize = 2000;

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ClusterLogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

impl Default for ClusterLogLevel {
    fn default() -> Self {
        Self::Info
    }
}

impl ClusterLogLevel {
    fn rank(self) -> u8 {
        match self {
            Self::Trace => 0,
            Self::Debug => 1,
            Self::Info => 2,
            Self::Warn => 3,
            Self::Error => 4,
        }
    }

    fn from_rank(rank: u8) -> Self {
        match rank {
            0 => Self::Trace,
            1 => Self::Debug,
            3 => Self::Warn,
            4 => Self::Error,
            _ => Self::Info,
        }
    }

    fn allows(self, level: &tracing::Level) -> bool {
        let rank = match *level {
            tracing::Level::TRACE => 0,
            tracing::Level::DEBUG => 1,
            tracing::Level::INFO => 2,
            tracing::Level::WARN => 3,
            tracing::Level::ERROR => 4,
        };
        rank >= self.rank()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LogEntry {
    pub node_id: String,
    pub node_name: String,
    pub deploy_id: String,
    pub origin_at: String,
    pub level: String,
    pub target: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LogBatch {
    pub source_node_id: String,
    pub entries: Vec<LogEntry>,
    pub dropped: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LogResponse {
    pub accepted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredLogEntry {
    pub received_seq: u64,
    pub received_at: String,
    pub node_id: String,
    pub node_name: String,
    pub deploy_id: String,
    pub origin_at: String,
    pub level: String,
    pub target: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LogList {
    pub entries: Vec<StoredLogEntry>,
    pub dropped: u64,
}

#[derive(Debug, Clone)]
pub struct LogQueue {
    sender: mpsc::Sender<LogEntry>,
    dropped: Arc<AtomicU64>,
}

impl LogQueue {
    pub fn with_capacity(capacity: usize) -> (Self, mpsc::Receiver<LogEntry>) {
        let (sender, receiver) = mpsc::channel(capacity);
        (
            Self {
                sender,
                dropped: Arc::new(AtomicU64::new(0)),
            },
            receiver,
        )
    }

    pub fn try_push(&self, entry: LogEntry) -> bool {
        match self.sender.try_send(entry) {
            Ok(()) => true,
            Err(_) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }

    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    fn take_dropped(&self) -> u64 {
        self.dropped.swap(0, Ordering::Relaxed)
    }
}

#[derive(Debug, Clone, Default)]
struct LogContext {
    node_id: String,
    node_name: String,
    deploy_id: String,
}

/// Handle used by both the tracing layer and the runtime/policy tasks.
pub struct LogCapture {
    queue: LogQueue,
    context: ArcSwap<LogContext>,
    enabled: AtomicBool,
    min_level: AtomicU8,
}

impl LogCapture {
    pub fn new(capacity: usize) -> (Arc<Self>, mpsc::Receiver<LogEntry>) {
        let (queue, receiver) = LogQueue::with_capacity(capacity);
        (
            Arc::new(Self {
                queue,
                context: ArcSwap::from_pointee(LogContext::default()),
                enabled: AtomicBool::new(false),
                min_level: AtomicU8::new(ClusterLogLevel::default().rank()),
            }),
            receiver,
        )
    }

    pub fn set_identity(&self, node_id: impl Into<String>, node_name: impl Into<String>) {
        let node_id = node_id.into();
        let node_name = node_name.into();
        self.context.rcu(|current| {
            let mut next = (**current).clone();
            next.node_id = node_id.clone();
            next.node_name = node_name.clone();
            Arc::new(next)
        });
    }

    pub fn set_deploy_id(&self, deploy_id: impl Into<String>) {
        let deploy_id = deploy_id.into();
        self.context.rcu(|current| {
            let mut next = (**current).clone();
            next.deploy_id = deploy_id.clone();
            Arc::new(next)
        });
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Release);
    }

    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    pub fn set_min_level(&self, level: ClusterLogLevel) {
        self.min_level.store(level.rank(), Ordering::Release);
    }

    pub fn min_level(&self) -> ClusterLogLevel {
        ClusterLogLevel::from_rank(self.min_level.load(Ordering::Acquire))
    }

    fn record(&self, event: &Event<'_>) {
        if !self.enabled()
            || !self.min_level().allows(event.metadata().level())
            || event.metadata().target() == CLUSTER_LOGS_QUIET_TARGET
            || event.metadata().target() == MEMBERSHIP_TARGET
        {
            return;
        }
        let context = self.context.load();
        let mut visitor = EventVisitor::default();
        event.record(&mut visitor);
        let message = visitor.render();
        let _ = self.queue.try_push(LogEntry {
            node_id: context.node_id.clone(),
            node_name: context.node_name.clone(),
            deploy_id: context.deploy_id.clone(),
            origin_at: chrono::Utc::now().to_rfc3339(),
            level: event.metadata().level().to_string(),
            target: event.metadata().target().to_string(),
            message,
        });
    }

    fn take_dropped(&self) -> u64 {
        self.queue.take_dropped()
    }
}

#[derive(Default)]
struct EventVisitor {
    message: Option<String>,
    fields: Vec<String>,
}

impl EventVisitor {
    fn render(self) -> String {
        match (self.message, self.fields.is_empty()) {
            (Some(message), true) => message,
            (Some(message), false) => format!("{message} {}", self.fields.join(" ")),
            (None, false) => self.fields.join(" "),
            (None, true) => String::new(),
        }
    }
}

impl tracing::field::Visit for EventVisitor {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let rendered = format!("{value:?}");
        if field.name() == "message" {
            self.message = Some(rendered.trim_matches('"').to_string());
        } else {
            self.fields.push(format!("{}={rendered}", field.name()));
        }
    }
}

pub struct CaptureLayer {
    capture: Arc<LogCapture>,
}

impl CaptureLayer {
    pub fn new(capture: Arc<LogCapture>) -> Self {
        Self { capture }
    }
}

impl<S> Layer<S> for CaptureLayer
where
    S: Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
{
    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        let in_membership = ctx
            .event_scope(event)
            .is_some_and(|mut scope| scope.any(|span| span.name() == MEMBERSHIP_SPAN));
        if in_membership {
            return;
        }
        self.capture.record(event);
    }
}

#[derive(Debug, Clone)]
pub struct LogOutbound {
    pub peer_id: EndpointId,
    pub addr_candidates: Vec<String>,
    pub request: LogBatch,
}

#[derive(Debug, Clone, Default)]
pub struct ClusterLogsCodec;

async fn read_msg<T, R>(io: &mut R) -> std::io::Result<T>
where
    T: serde::de::DeserializeOwned,
    R: AsyncRead + Unpin + Send,
{
    let mut len_buf = [0_u8; 4];
    io.read_exact(&mut len_buf).await?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > MAX_LOG_PAYLOAD_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "cluster log frame exceeds the size bound",
        ));
    }
    let mut data = vec![0_u8; len];
    io.read_exact(&mut data).await?;
    serde_json::from_slice(&data)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error.to_string()))
}

async fn write_msg<T, W>(io: &mut W, message: &T) -> std::io::Result<()>
where
    T: Serialize,
    W: AsyncWrite + Unpin + Send,
{
    let data = serde_json::to_vec(message)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error.to_string()))?;
    if data.len() > MAX_LOG_PAYLOAD_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "cluster log frame exceeds the size bound",
        ));
    }
    io.write_all(&(data.len() as u32).to_be_bytes()).await?;
    io.write_all(&data).await
}

#[async_trait]
impl Codec for ClusterLogsCodec {
    const PROTOCOL: &'static str = CLUSTER_LOGS_PROTOCOL;
    type Request = LogBatch;
    type Response = LogResponse;

    async fn read_request<T>(&mut self, io: &mut T) -> std::io::Result<Self::Request>
    where
        T: AsyncRead + Unpin + Send,
    {
        read_msg(io).await
    }

    async fn read_response<T>(&mut self, io: &mut T) -> std::io::Result<Self::Response>
    where
        T: AsyncRead + Unpin + Send,
    {
        read_msg(io).await
    }

    async fn write_request<T>(&mut self, io: &mut T, request: Self::Request) -> std::io::Result<()>
    where
        T: AsyncWrite + Unpin + Send,
    {
        write_msg(io, &request).await
    }

    async fn write_response<T>(
        &mut self,
        io: &mut T,
        response: Self::Response,
    ) -> std::io::Result<()>
    where
        T: AsyncWrite + Unpin + Send,
    {
        write_msg(io, &response).await
    }
}

/// Cluster log state.
///
/// Every node captures its own lines and, while the admin's policy has
/// collection on, sends them to every admin. What an admin does with them is
/// the logs plugin's: it hands each batch to the plugin (`cluster_logs`
/// event), which stores, orders and prunes them, and answers the console's
/// reads (`cluster_logs.list`, the Deployment Logs screen). Apart from the
/// plugin, every admin keeps the last [`CONSOLE_LINES`] in memory for the
/// cluster console (`recent`), so a network without the plugin still reads
/// its process and engine lines live.
pub struct ClusterLogs {
    capture: Arc<LogCapture>,
    to_plugin: mpsc::Sender<LogBatch>,
    plugin_queue: Mutex<Option<mpsc::Receiver<LogBatch>>>,
    plugins: std::sync::OnceLock<Arc<crate::plugins::PluginManager>>,
    dropped: AtomicU64,
    admin_receiver: AtomicBool,
    started: AtomicBool,
    local_receiver: Mutex<Option<mpsc::Receiver<LogEntry>>>,
    live: broadcast::Sender<StoredLogEntry>,
    console: Mutex<std::collections::VecDeque<StoredLogEntry>>,
    console_seq: AtomicU64,
}

impl ClusterLogs {
    pub fn new(capture: Arc<LogCapture>, local_receiver: mpsc::Receiver<LogEntry>) -> Arc<Self> {
        let (to_plugin, plugin_queue) = mpsc::channel(LOG_PLUGIN_QUEUE_CAPACITY);
        let (live, _) = broadcast::channel(256);
        Arc::new(Self {
            capture,
            to_plugin,
            plugin_queue: Mutex::new(Some(plugin_queue)),
            plugins: std::sync::OnceLock::new(),
            dropped: AtomicU64::new(0),
            admin_receiver: AtomicBool::new(false),
            started: AtomicBool::new(false),
            local_receiver: Mutex::new(Some(local_receiver)),
            live,
            console: Mutex::new(std::collections::VecDeque::with_capacity(CONSOLE_LINES)),
            console_seq: AtomicU64::new(0),
        })
    }

    /// Connects the admin side to the logs plugin: the batches this node
    /// accepts go to it, in order, from one task.
    pub(crate) fn attach_plugins(self: &Arc<Self>, plugins: Arc<crate::plugins::PluginManager>) {
        if self.plugins.set(plugins.clone()).is_err() {
            return;
        }
        let Some(mut queue) = self
            .plugin_queue
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
        else {
            return;
        };
        let service = self.clone();
        tokio::spawn(async move {
            // One warning per failing stretch, not per batch: the warning is
            // itself a process-log line, and a plugin refusing every batch
            // (an older one without `cluster_logs`) fed its own refusal back
            // through the capture ten times a second.
            let mut failing = false;
            while let Some(batch) = queue.recv().await {
                // Without the plugin the batch already reached the console's
                // memory; there is no one else to hand it to, and no warning.
                if !plugins
                    .status(crate::plugins::LOGS_PLUGIN_CODE)
                    .await
                    .is_some_and(|status| status.active)
                {
                    failing = false;
                    continue;
                }
                let lost = batch.entries.len() as u64 + batch.dropped;
                let event = serde_json::json!({
                    "type": "cluster_logs",
                    "source_node_id": batch.source_node_id,
                    "entries": batch.entries,
                    "dropped": batch.dropped,
                });
                match plugins
                    .ingest_event(crate::plugins::LOGS_PLUGIN_CODE, event)
                    .await
                {
                    Ok(()) => {
                        if failing {
                            tracing::info!(target: CLUSTER_LOGS_QUIET_TARGET, "the logs plugin accepts the cluster process logs again");
                        }
                        failing = false;
                    }
                    Err(error) => {
                        service.dropped.fetch_add(lost, Ordering::Relaxed);
                        if !failing {
                            tracing::warn!(
                                target: CLUSTER_LOGS_QUIET_TARGET,
                                %error,
                                "the logs plugin refused the cluster process logs; the lines are discarded until it accepts them (a plugin older than this version does not know the cluster_logs event: update the plugin)"
                            );
                        }
                        failing = true;
                    }
                }
            }
        });
    }

    pub fn capture(&self) -> Arc<LogCapture> {
        self.capture.clone()
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.capture.set_enabled(enabled);
    }

    pub fn enabled(&self) -> bool {
        self.capture.enabled()
    }

    pub fn set_identity(&self, node_id: impl Into<String>, node_name: impl Into<String>) {
        self.capture.set_identity(node_id, node_name);
    }

    pub fn set_admin_receiver(&self, enabled: bool) {
        self.admin_receiver.store(enabled, Ordering::Release);
    }

    /// Takes a batch `sender` - the live peer the swarm connection belongs
    /// to - sent about itself. A batch that claims another source, or lines
    /// of another node, is refused: no member writes into another's log.
    pub fn try_ingest_remote(&self, sender: &str, batch: LogBatch) -> bool {
        if !self.admin_receiver.load(Ordering::Acquire)
            || batch.entries.len() > LOG_BATCH_MAX_ENTRIES
            || batch.source_node_id != sender
            || batch.entries.iter().any(|entry| entry.node_id != sender)
        {
            self.dropped.fetch_add(
                batch.entries.len() as u64 + batch.dropped,
                Ordering::Relaxed,
            );
            return false;
        }
        self.try_ingest(batch)
    }

    fn try_ingest(&self, batch: LogBatch) -> bool {
        let received_at = chrono::Utc::now().to_rfc3339();
        let mut console = self.console.lock().unwrap_or_else(|e| e.into_inner());
        for entry in &batch.entries {
            let stored = StoredLogEntry {
                received_seq: self.console_seq.fetch_add(1, Ordering::Relaxed) + 1,
                received_at: received_at.clone(),
                node_id: entry.node_id.clone(),
                node_name: entry.node_name.clone(),
                deploy_id: entry.deploy_id.clone(),
                origin_at: entry.origin_at.clone(),
                level: entry.level.clone(),
                target: entry.target.clone(),
                message: entry.message.clone(),
            };
            if console.len() == CONSOLE_LINES {
                console.pop_front();
            }
            console.push_back(stored.clone());
            let _ = self.live.send(stored);
        }
        drop(console);
        match self.to_plugin.try_send(batch.clone()) {
            Ok(()) => true,
            Err(_) => {
                self.dropped.fetch_add(
                    batch.entries.len() as u64 + batch.dropped,
                    Ordering::Relaxed,
                );
                false
            }
        }
    }

    pub fn start(
        self: &Arc<Self>,
        network: Arc<Network>,
        assignment: Arc<TokioRwLock<Option<crate::model::LayerAssignment>>>,
        outbound: mpsc::Sender<LogOutbound>,
    ) {
        if self.started.swap(true, Ordering::AcqRel) {
            return;
        }
        let Some(mut receiver) = self
            .local_receiver
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
        else {
            return;
        };
        let service = self.clone();
        tokio::spawn(async move {
            let mut pending = Vec::with_capacity(LOG_BATCH_MAX_ENTRIES);
            let mut ticker = tokio::time::interval(LOG_BATCH_INTERVAL);
            loop {
                tokio::select! {
                    entry = receiver.recv() => {
                        let Some(entry) = entry else { break };
                        pending.push(entry);
                        if pending.len() >= LOG_BATCH_MAX_ENTRIES {
                            flush_local(&service, &network, &mut pending, &outbound).await;
                        }
                    }
                    _ = ticker.tick() => {
                        flush_local(&service, &network, &mut pending, &outbound).await;
                    }
                }
            }
        });

        let service = self.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_millis(250));
            loop {
                ticker.tick().await;
                let deploy_id = assignment
                    .read()
                    .await
                    .as_ref()
                    .map(|assignment| assignment.deploy_id.clone())
                    .unwrap_or_default();
                service.capture.set_deploy_id(deploy_id);
            }
        });
    }

    pub fn try_send_dropped(&self, count: u64) {
        self.dropped.fetch_add(count, Ordering::Relaxed);
    }

    /// The console's read, answered by the logs plugin. `None` when the
    /// plugin is not active on this node.
    pub async fn list(
        &self,
        deploy_id: Option<&str>,
        limit: Option<usize>,
    ) -> Result<Option<LogList>> {
        let Some(plugins) = self.plugins.get() else {
            return Ok(None);
        };
        let Some(answer) = plugins
            .query_audit(
                crate::plugins::LOGS_PLUGIN_CODE,
                "cluster_logs.list",
                serde_json::json!({ "deploy_id": deploy_id, "limit": limit }),
            )
            .await
        else {
            return Ok(None);
        };
        let mut logs: LogList = serde_json::from_value(answer)?;
        logs.dropped = logs
            .dropped
            .saturating_add(self.dropped.load(Ordering::Relaxed))
            .saturating_add(self.capture.queue.dropped());
        Ok(Some(logs))
    }

    /// The cluster console's read: the last lines this admin received, from
    /// memory, with no plugin. `deploy_id` keeps one deployment's lines.
    pub fn recent(&self, deploy_id: Option<&str>, limit: Option<usize>) -> LogList {
        let limit = limit.unwrap_or(500).clamp(1, CONSOLE_LINES);
        let console = self.console.lock().unwrap_or_else(|e| e.into_inner());
        let matching: Vec<&StoredLogEntry> = console
            .iter()
            .filter(|entry| deploy_id.is_none_or(|id| entry.deploy_id == id))
            .collect();
        let skip = matching.len().saturating_sub(limit);
        LogList {
            entries: matching[skip..].iter().map(|e| (*e).clone()).collect(),
            dropped: self.capture.queue.dropped(),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<StoredLogEntry> {
        self.live.subscribe()
    }
}

async fn flush_local(
    service: &ClusterLogs,
    network: &Network,
    pending: &mut Vec<LogEntry>,
    outbound: &mpsc::Sender<LogOutbound>,
) {
    let dropped = service.capture.take_dropped();
    if pending.is_empty() && dropped == 0 {
        return;
    }
    let entries = std::mem::take(pending);
    let batch = LogBatch {
        source_node_id: network.node_id.clone(),
        entries,
        dropped,
    };
    if service.admin_receiver.load(Ordering::Acquire) {
        service.try_ingest(batch.clone());
    }
    let peers = network.admin_peers().await;
    let mut sent = 0usize;
    for (peer_id, addr_candidates) in peers {
        if outbound
            .try_send(LogOutbound {
                peer_id,
                addr_candidates,
                request: batch.clone(),
            })
            .is_ok()
        {
            sent += 1;
        }
    }
    if !service.admin_receiver.load(Ordering::Acquire) && sent == 0 {
        service.try_send_dropped(batch.entries.len() as u64 + batch.dropped);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(message: &str) -> LogEntry {
        LogEntry {
            node_id: "node-a".into(),
            node_name: "salem".into(),
            deploy_id: "deploy-1".into(),
            origin_at: "2026-09-04T12:00:00Z".into(),
            level: "INFO".into(),
            target: "node::test".into(),
            message: message.into(),
        }
    }

    #[test]
    fn a_bounded_queue_drops_without_blocking_and_counts_losses() {
        let (queue, mut receiver) = LogQueue::with_capacity(1);

        assert!(queue.try_push(entry("primeira")));
        assert!(!queue.try_push(entry("segunda")));
        assert_eq!(queue.dropped(), 1);
        assert_eq!(receiver.try_recv().unwrap().message, "primeira");
    }

    #[test]
    fn a_full_tracing_emission_drops_and_counts_without_waiting() {
        use tracing_subscriber::prelude::*;

        let (capture, mut receiver) = LogCapture::new(1);
        capture.set_identity("node-a", "salem");
        capture.set_enabled(true);
        let subscriber = tracing_subscriber::registry().with(CaptureLayer::new(capture.clone()));

        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(target: "cluster_logs_test", "primeira");
            tracing::info!(target: "cluster_logs_test", "segunda");
        });

        assert_eq!(capture.queue.dropped(), 1);
        assert_eq!(receiver.try_recv().unwrap().message, "primeira");
    }

    #[test]
    fn capture_drops_debug_by_default_without_filtering_the_subscriber() {
        use std::sync::atomic::AtomicUsize;
        use tracing_subscriber::layer::Context;
        use tracing_subscriber::prelude::*;

        struct Counter(Arc<AtomicUsize>);
        impl<S> Layer<S> for Counter
        where
            S: Subscriber,
        {
            fn on_event(&self, _event: &Event<'_>, _ctx: Context<'_, S>) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }

        let (capture, mut receiver) = LogCapture::new(8);
        capture.set_enabled(true);
        let observed = Arc::new(AtomicUsize::new(0));
        let subscriber = tracing_subscriber::registry()
            .with(Counter(observed.clone()))
            .with(CaptureLayer::new(capture));

        tracing::subscriber::with_default(subscriber, || {
            tracing::trace!(target: "cluster_logs_test", "nao persistir trace");
            tracing::debug!(target: "cluster_logs_test", "nao persistir");
            tracing::info!(target: "cluster_logs_test", "persistir");
            tracing::warn!(target: "cluster_logs_test", "persistir warn");
            tracing::error!(target: "cluster_logs_test", "persistir error");
        });

        assert_eq!(observed.load(Ordering::Relaxed), 5);
        assert_eq!(receiver.try_recv().unwrap().message, "persistir");
        assert_eq!(receiver.try_recv().unwrap().message, "persistir warn");
        assert_eq!(receiver.try_recv().unwrap().message, "persistir error");
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn nothing_about_a_membership_is_captured_for_the_own_admins() {
        use tracing_subscriber::prelude::*;

        let (capture, mut receiver) = LogCapture::new(8);
        capture.set_enabled(true);
        let subscriber = tracing_subscriber::registry().with(CaptureLayer::new(capture));
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(target: MEMBERSHIP_TARGET, network = "B", "joined B");
            let span = tracing::info_span!("membership");
            span.in_scope(|| {
                tracing::info!(target: "cluster_logs_test", "a deploy for network B");
                let inner = tracing::info_span!("apply");
                inner.in_scope(|| tracing::warn!(target: "cluster_logs_test", "loading B's slice"));
            });
            tracing::info!(target: "cluster_logs_test", "own network line");
        });
        assert_eq!(receiver.try_recv().unwrap().message, "own network line");
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn capture_accepts_debug_when_the_threshold_is_configured() {
        use tracing_subscriber::prelude::*;

        let (capture, mut receiver) = LogCapture::new(8);
        capture.set_min_level(ClusterLogLevel::Debug);
        capture.set_enabled(true);
        let subscriber = tracing_subscriber::registry().with(CaptureLayer::new(capture));

        tracing::subscriber::with_default(subscriber, || {
            tracing::trace!(target: "cluster_logs_test", "trace nao configuravel");
            tracing::debug!(target: "cluster_logs_test", "debug configuravel");
        });

        assert_eq!(receiver.try_recv().unwrap().message, "debug configuravel");
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn microbenchmark_of_enqueue_and_batch_per_line() {
        const ITERATIONS: usize = 50_000;
        let template = entry("benchmark");
        let (queue, mut receiver) = LogQueue::with_capacity(ITERATIONS);

        let enqueue_started = std::time::Instant::now();
        for _ in 0..ITERATIONS {
            assert!(std::hint::black_box(queue.try_push(template.clone())));
        }
        let enqueue_elapsed = enqueue_started.elapsed();

        let batching_started = std::time::Instant::now();
        let mut pending = Vec::with_capacity(LOG_BATCH_MAX_ENTRIES);
        let mut batches = 0;
        let mut received = 0;
        while let Ok(log) = receiver.try_recv() {
            pending.push(std::hint::black_box(log));
            received += 1;
            if pending.len() == LOG_BATCH_MAX_ENTRIES {
                std::hint::black_box(&pending);
                pending.clear();
                batches += 1;
            }
        }
        if !pending.is_empty() {
            std::hint::black_box(&pending);
            batches += 1;
        }
        let batching_elapsed = batching_started.elapsed();

        assert_eq!(received, ITERATIONS);
        assert_eq!(queue.dropped(), 0);
        assert_eq!(batches, ITERATIONS.div_ceil(LOG_BATCH_MAX_ENTRIES));
        eprintln!(
            "cluster_logs_microbenchmark entries={ITERATIONS} batches={batches} enqueue_ns_per_line={} batch_ns_per_line={}",
            enqueue_elapsed.as_nanos() / ITERATIONS as u128,
            batching_elapsed.as_nanos() / ITERATIONS as u128,
        );
    }

    #[test]
    fn a_batch_preserves_the_arrival_order_and_the_deploy_id() {
        let first = entry("arrived first");
        let second = entry("arrived later");
        let batch = LogBatch {
            source_node_id: "node-a".into(),
            entries: vec![first.clone(), second.clone()],
            dropped: 0,
        };

        assert_eq!(batch.entries, vec![first, second]);
        assert_eq!(batch.entries[0].deploy_id, "deploy-1");
    }

    #[tokio::test]
    async fn an_admin_delivers_the_accepted_batches_to_the_plugin_in_order() {
        let (capture, receiver) = LogCapture::new(8);
        let service = ClusterLogs::new(capture, receiver);
        service.set_admin_receiver(true);
        assert!(service.try_ingest_remote(
            "node-a",
            LogBatch {
                source_node_id: "node-a".into(),
                entries: vec![entry("first")],
                dropped: 2,
            }
        ));
        assert!(service.try_ingest_remote(
            "node-a",
            LogBatch {
                source_node_id: "node-a".into(),
                entries: vec![entry("segundo")],
                dropped: 0,
            }
        ));
        let mut queue = service
            .plugin_queue
            .lock()
            .unwrap()
            .take()
            .expect("plugin queue");
        assert_eq!(queue.recv().await.unwrap().entries[0].message, "first");
        assert_eq!(queue.recv().await.unwrap().entries[0].message, "segundo");
    }

    #[test]
    fn messages_from_the_logs_path_itself_are_not_captured() {
        use tracing_subscriber::prelude::*;

        let (capture, mut receiver) = LogCapture::new(8);
        capture.set_enabled(true);
        let subscriber = tracing_subscriber::registry().with(CaptureLayer::new(capture.clone()));
        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!(target: CLUSTER_LOGS_QUIET_TARGET, "the plugin refused the batch");
            tracing::warn!(target: "cluster_logs_test", "linha comum");
        });

        assert_eq!(receiver.try_recv().unwrap().message, "linha comum");
        assert!(receiver.try_recv().is_err());
    }

    /// A batch is bound to the swarm connection it came on: a member cannot
    /// write lines into another node's log.
    #[tokio::test]
    async fn a_batch_about_another_node_is_refused() {
        let (capture, receiver) = LogCapture::new(8);
        let service = ClusterLogs::new(capture, receiver);
        service.set_admin_receiver(true);
        let batch = || LogBatch {
            source_node_id: "node-a".into(),
            entries: vec![entry("forged")],
            dropped: 0,
        };
        assert!(!service.try_ingest_remote("node-b", batch()));
        let mut mixed = batch();
        mixed.source_node_id = "node-b".into();
        assert!(!service.try_ingest_remote("node-b", mixed));
        assert!(service.try_ingest_remote("node-a", batch()));
    }

    #[tokio::test]
    async fn a_non_admin_refuses_and_counts_the_batch() {
        let (capture, receiver) = LogCapture::new(8);
        let service = ClusterLogs::new(capture, receiver);
        assert!(!service.try_ingest_remote(
            "node-a",
            LogBatch {
                source_node_id: "node-a".into(),
                entries: vec![entry("refused")],
                dropped: 1,
            }
        ));
        assert_eq!(service.dropped.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn the_console_keeps_the_last_lines_without_the_plugin() {
        let (capture, receiver) = LogCapture::new(8);
        let service = ClusterLogs::new(capture, receiver);
        service.set_admin_receiver(true);
        let mut other = entry("other deployment");
        other.deploy_id = "deploy-2".into();
        service.try_ingest(LogBatch {
            source_node_id: "node-a".into(),
            entries: vec![entry("first"), other, entry("engine: out of memory")],
            dropped: 0,
        });
        let all = service.recent(None, None);
        assert_eq!(all.entries.len(), 3);
        assert_eq!(all.entries[0].received_seq, 1);
        let one = service.recent(Some("deploy-1"), Some(1));
        assert_eq!(one.entries.len(), 1);
        assert_eq!(one.entries[0].message, "engine: out of memory");
    }

    #[tokio::test]
    async fn without_the_plugin_reading_answers_that_there_is_no_collection() {
        let (capture, receiver) = LogCapture::new(8);
        let service = ClusterLogs::new(capture, receiver);
        assert!(service.list(None, None).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_local_batch_is_sent_to_all_known_admins() {
        let network =
            crate::network::Network::testkit("worker".into(), "pk".into(), vec![], None, None)
                .await
                .expect("rede de teste");
        let mut admin = crate::gateway::testkit::peer("secondary", "secondary", 8081);
        admin.profile = crate::profile::NodeProfile::Admin;
        admin.endpoint_id = Some(crate::p2p::random_endpoint_id().to_string());
        network
            .peers
            .write()
            .await
            .insert(admin.node_id.clone(), admin);

        let (capture, receiver) = LogCapture::new(LOG_CAPTURE_QUEUE_CAPACITY);
        let logs = ClusterLogs::new(capture, receiver);
        let (outbound, mut received) = mpsc::channel(4);
        let mut pending = vec![entry("replicar")];
        flush_local(&logs, &network, &mut pending, &outbound).await;

        let message = received
            .recv()
            .await
            .expect("batch for the secondary admin");
        assert_eq!(message.request.entries[0].message, "replicar");
        assert_eq!(message.request.source_node_id, "worker");
    }
}
