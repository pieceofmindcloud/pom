//! Global chat channel over the p2p endpoint.
//!
//! The types and limits live in this module so that the protocol, the gateway and
//! the interface share the same boundary. The endpoint worker is added after these
//! contracts are validated; nothing here depends on the inference tunnel.

use crate::p2p::Codec;
use anyhow::{Context, Result};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use futures::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, oneshot, RwLock};

pub const NETWORK_CHAT_PROTOCOL: &str = "/pom/network-chat/1.0.0";
pub const NETWORK_CHAT_ROOM: &str = "network";

#[derive(Debug, Clone, Copy)]
pub struct NetworkChatLimits;

impl NetworkChatLimits {
    pub const FRAME_BYTES: usize = 12 * 1024 * 1024;
    pub const TEXT_BYTES: usize = 8 * 1024;
    pub const FILE_BYTES: usize = 8 * 1024 * 1024;
    pub const NAME_BYTES: usize = 255;
    pub const ROOM_BYTES: usize = 128;
    pub const NODE_ID_BYTES: usize = 128;
    pub const NOTICE_TITLE_BYTES: usize = 200;
    pub const NOTICE_BODY_BYTES: usize = 2 * 1024;
    pub const PLUGIN_CODE_BYTES: usize = 64;
}

/// How many plugin notices stay in each node's memory and for how long.
/// Notices are not conversation history: they do not go to `pom.db`.
const NOTICE_CAPACITY: usize = 50;
const NOTICE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const NOTICE_LEVELS: [&str; 4] = ["info", "success", "warning", "error"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChatAction {
    Text {
        message_id: String,
        room_id: String,
        sender_node_id: String,
        recipient_node_id: Option<String>,
        text: String,
        sent_at: DateTime<Utc>,
    },
    File {
        message_id: String,
        room_id: String,
        sender_node_id: String,
        recipient_node_id: Option<String>,
        file_name: String,
        mime_type: String,
        data: Vec<u8>,
        sent_at: DateTime<Utc>,
    },
    Typing {
        message_id: String,
        room_id: String,
        sender_node_id: String,
        recipient_node_id: Option<String>,
        is_typing: bool,
        sent_at: DateTime<Utc>,
    },
    /// Notice sent by a plugin to the network's users (`pom-plugin-events/v1`,
    /// command `notification.notify` with `scope: "network"`). It travels the same
    /// authenticated path as the Chat, but stays only in each node's memory.
    PluginNotice {
        message_id: String,
        room_id: String,
        sender_node_id: String,
        recipient_node_id: Option<String>,
        plugin_code: String,
        title: String,
        body: String,
        level: String,
        sent_at: DateTime<Utc>,
    },
    /// A candidate is present in the lobby (`network_lobby.rs`). Only the
    /// principal originates it, from a lobby request it authenticated by the
    /// transport; `sender_node_id` is the candidate. Kept in memory only.
    LobbyPresence {
        message_id: String,
        room_id: String,
        sender_node_id: String,
        recipient_node_id: Option<String>,
        card: crate::network_lobby::LobbyCard,
        sent_at: DateTime<Utc>,
    },
    /// The principal closed a candidate's lobby thread (`room_id`) because
    /// the candidate was approved: every admin erases it. Only the principal
    /// originates it.
    LobbyClosed {
        message_id: String,
        room_id: String,
        sender_node_id: String,
        recipient_node_id: Option<String>,
        sent_at: DateTime<Utc>,
    },
}

impl ChatAction {
    pub fn text_message(
        room_id: impl Into<String>,
        sender_node_id: impl Into<String>,
        text: impl Into<String>,
    ) -> Self {
        Self::Text {
            message_id: uuid::Uuid::new_v4().simple().to_string(),
            room_id: room_id.into(),
            sender_node_id: sender_node_id.into(),
            recipient_node_id: None,
            text: text.into(),
            sent_at: Utc::now(),
        }
    }

    pub fn sender_node_id(&self) -> &str {
        match self {
            Self::Text { sender_node_id, .. }
            | Self::File { sender_node_id, .. }
            | Self::Typing { sender_node_id, .. }
            | Self::PluginNotice { sender_node_id, .. }
            | Self::LobbyPresence { sender_node_id, .. }
            | Self::LobbyClosed { sender_node_id, .. } => sender_node_id,
        }
    }

    pub fn room_id(&self) -> &str {
        match self {
            Self::Text { room_id, .. }
            | Self::File { room_id, .. }
            | Self::Typing { room_id, .. }
            | Self::PluginNotice { room_id, .. }
            | Self::LobbyPresence { room_id, .. }
            | Self::LobbyClosed { room_id, .. } => room_id,
        }
    }

    pub fn message_id(&self) -> &str {
        match self {
            Self::Text { message_id, .. }
            | Self::File { message_id, .. }
            | Self::Typing { message_id, .. }
            | Self::PluginNotice { message_id, .. }
            | Self::LobbyPresence { message_id, .. }
            | Self::LobbyClosed { message_id, .. } => message_id,
        }
    }

    pub fn recipient_node_id(&self) -> Option<&str> {
        match self {
            Self::Text {
                recipient_node_id, ..
            }
            | Self::File {
                recipient_node_id, ..
            }
            | Self::Typing {
                recipient_node_id, ..
            }
            | Self::PluginNotice {
                recipient_node_id, ..
            }
            | Self::LobbyPresence {
                recipient_node_id, ..
            }
            | Self::LobbyClosed {
                recipient_node_id, ..
            } => recipient_node_id.as_deref(),
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Text { .. } => "text",
            Self::File { .. } => "file",
            Self::Typing { .. } => "typing",
            Self::PluginNotice { .. } => "plugin_notice",
            Self::LobbyPresence { .. } => "lobby_presence",
            Self::LobbyClosed { .. } => "lobby_closed",
        }
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text { text, .. } => Some(text),
            Self::PluginNotice { body, .. } => Some(body),
            Self::File { .. }
            | Self::Typing { .. }
            | Self::LobbyPresence { .. }
            | Self::LobbyClosed { .. } => None,
        }
    }

    pub fn is_typing(&self) -> bool {
        matches!(
            self,
            Self::Typing {
                is_typing: true,
                ..
            }
        )
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.message_id().is_empty()
            || self.message_id().len() > NetworkChatLimits::NODE_ID_BYTES
        {
            return Err("message_id_invalid");
        }
        if self.room_id().is_empty() || self.room_id().len() > NetworkChatLimits::ROOM_BYTES {
            return Err("room_too_large");
        }
        if self.sender_node_id().is_empty()
            || self.sender_node_id().len() > NetworkChatLimits::NODE_ID_BYTES
        {
            return Err("sender_node_id_invalid");
        }
        match self {
            Self::Text { text, .. } if text.len() > NetworkChatLimits::TEXT_BYTES => {
                Err("text_too_large")
            }
            Self::File { file_name, .. } if file_name.is_empty() => Err("file_name_empty"),
            Self::File {
                file_name, data, ..
            } if file_name.len() > NetworkChatLimits::NAME_BYTES => Err("file_name_too_large"),
            Self::File { data, .. } if data.len() > NetworkChatLimits::FILE_BYTES => {
                Err("file_too_large")
            }
            Self::PluginNotice {
                plugin_code,
                title,
                body,
                level,
                ..
            } => {
                let code_ok = !plugin_code.is_empty()
                    && plugin_code.len() <= NetworkChatLimits::PLUGIN_CODE_BYTES
                    && plugin_code.as_bytes()[0].is_ascii_lowercase()
                    && plugin_code
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
                if !code_ok {
                    Err("plugin_code_invalid")
                } else if title.trim().is_empty()
                    || title.len() > NetworkChatLimits::NOTICE_TITLE_BYTES
                {
                    Err("notice_title_invalid")
                } else if body.len() > NetworkChatLimits::NOTICE_BODY_BYTES {
                    Err("notice_body_too_large")
                } else if !NOTICE_LEVELS.contains(&level.as_str()) {
                    Err("notice_level_invalid")
                } else {
                    Ok(())
                }
            }
            Self::LobbyPresence { room_id, .. } if room_id != crate::network_lobby::LOBBY_ROOM => {
                Err("lobby_room_invalid")
            }
            Self::LobbyClosed { room_id, .. }
                if crate::network_lobby::thread_candidate(room_id).is_none() =>
            {
                Err("lobby_room_invalid")
            }
            Self::Text { .. }
            | Self::File { .. }
            | Self::Typing { .. }
            | Self::LobbyPresence { .. }
            | Self::LobbyClosed { .. } => Ok(()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatRequest {
    pub action: ChatAction,
    /// The browser's API key, checked by this node's own gateway and cleared
    /// before the request leaves it: an API key never leaves the node that
    /// minted it. Between nodes the sender is the transport's node, admitted
    /// by its membership.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub api_key: String,
    #[serde(default)]
    pub relayed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatResponse {
    pub accepted: bool,
    pub error: Option<String>,
}

impl ChatResponse {
    pub fn accepted() -> Self {
        Self {
            accepted: true,
            error: None,
        }
    }

    pub fn rejected(error: impl Into<String>) -> Self {
        Self {
            accepted: false,
            error: Some(error.into()),
        }
    }
}

#[derive(Debug)]
pub struct ChatOutbound {
    pub request: ChatRequest,
    pub reply: oneshot::Sender<ChatResponse>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChatEvent {
    pub message_id: String,
    pub room_id: String,
    pub sender_node_id: String,
    pub recipient_node_id: Option<String>,
    pub kind: String,
    pub text: Option<String>,
    pub file_name: Option<String>,
    pub mime_type: Option<String>,
    pub file_data: Vec<u8>,
    pub sent_at: String,
    /// Only in `plugin_notice`: the plugin that issued the notice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_code: Option<String>,
    /// Only in `plugin_notice`: the notice title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Only in `plugin_notice`: `info`, `success`, `warning` or `error`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<String>,
}

impl ChatEvent {
    pub fn from_action(action: &ChatAction) -> Self {
        match action {
            ChatAction::Text {
                message_id,
                room_id,
                sender_node_id,
                recipient_node_id,
                text,
                sent_at,
            } => Self {
                message_id: message_id.clone(),
                room_id: room_id.clone(),
                sender_node_id: sender_node_id.clone(),
                recipient_node_id: recipient_node_id.clone(),
                kind: "text".into(),
                text: Some(text.clone()),
                file_name: None,
                mime_type: None,
                file_data: Vec::new(),
                sent_at: sent_at.to_rfc3339(),
                plugin_code: None,
                title: None,
                level: None,
            },
            ChatAction::File {
                message_id,
                room_id,
                sender_node_id,
                recipient_node_id,
                file_name,
                mime_type,
                data,
                sent_at,
            } => Self {
                message_id: message_id.clone(),
                room_id: room_id.clone(),
                sender_node_id: sender_node_id.clone(),
                recipient_node_id: recipient_node_id.clone(),
                kind: "file".into(),
                text: None,
                file_name: Some(file_name.clone()),
                mime_type: Some(mime_type.clone()),
                file_data: data.clone(),
                sent_at: sent_at.to_rfc3339(),
                plugin_code: None,
                title: None,
                level: None,
            },
            ChatAction::Typing {
                message_id,
                room_id,
                sender_node_id,
                recipient_node_id,
                is_typing,
                sent_at,
            } => Self {
                message_id: message_id.clone(),
                room_id: room_id.clone(),
                sender_node_id: sender_node_id.clone(),
                recipient_node_id: recipient_node_id.clone(),
                kind: if *is_typing {
                    "typing"
                } else {
                    "typing_stopped"
                }
                .into(),
                text: None,
                file_name: None,
                mime_type: None,
                file_data: Vec::new(),
                sent_at: sent_at.to_rfc3339(),
                plugin_code: None,
                title: None,
                level: None,
            },
            ChatAction::PluginNotice {
                message_id,
                room_id,
                sender_node_id,
                recipient_node_id,
                plugin_code,
                title,
                body,
                level,
                sent_at,
            } => Self {
                message_id: message_id.clone(),
                room_id: room_id.clone(),
                sender_node_id: sender_node_id.clone(),
                recipient_node_id: recipient_node_id.clone(),
                kind: "plugin_notice".into(),
                text: Some(body.clone()),
                file_name: None,
                mime_type: None,
                file_data: Vec::new(),
                sent_at: sent_at.to_rfc3339(),
                plugin_code: Some(plugin_code.clone()),
                title: Some(title.clone()),
                level: Some(level.clone()),
            },
            ChatAction::LobbyPresence {
                message_id,
                room_id,
                sender_node_id,
                recipient_node_id,
                sent_at,
                ..
            }
            | ChatAction::LobbyClosed {
                message_id,
                room_id,
                sender_node_id,
                recipient_node_id,
                sent_at,
            } => Self {
                message_id: message_id.clone(),
                room_id: room_id.clone(),
                sender_node_id: sender_node_id.clone(),
                recipient_node_id: recipient_node_id.clone(),
                kind: action.kind().into(),
                text: None,
                file_name: None,
                mime_type: None,
                file_data: Vec::new(),
                sent_at: sent_at.to_rfc3339(),
                plugin_code: None,
                title: None,
                level: None,
            },
        }
    }
}

impl From<crate::db::NetworkChatMessageRecord> for ChatEvent {
    fn from(message: crate::db::NetworkChatMessageRecord) -> Self {
        Self {
            message_id: message.message_id,
            room_id: message.room_id,
            sender_node_id: message.sender_node_id,
            recipient_node_id: message.recipient_node_id,
            kind: message.kind,
            text: message.text,
            file_name: message.file_name,
            mime_type: message.mime_type,
            file_data: message.file_data,
            sent_at: message.sent_at,
            plugin_code: None,
            title: None,
            level: None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct RateWindow {
    started: Instant,
    count: u16,
    typing_started: Instant,
    typing_count: u16,
}

#[derive(Debug)]
enum PersistCommand {
    Action(ChatAction),
}

/// Channel state. Sending to the endpoint is always `try_send`; the service neither
/// knows nor shares the inference frame queue.
pub struct NetworkChat {
    database: Arc<crate::db::PomDb>,
    auth: Arc<RwLock<crate::config::Config>>,
    outbound: mpsc::Sender<ChatOutbound>,
    dropped: AtomicU64,
    enabled: std::sync::atomic::AtomicBool,
    live: broadcast::Sender<ChatEvent>,
    writer: std::sync::mpsc::SyncSender<PersistCommand>,
    rate: Mutex<HashMap<String, RateWindow>>,
    typing: Mutex<HashMap<String, (ChatEvent, Instant)>>,
    notices: Mutex<std::collections::VecDeque<(ChatEvent, Instant)>>,
    /// Candidates present in the lobby: fed by lobby requests on the
    /// principal and by relayed `LobbyPresence` frames on every other member.
    lobby_guests: crate::network_lobby::LobbyGuests,
    /// What this network publishes about itself to non-members, on the
    /// principal (`network_lobby::PublicStats`).
    public_stats: crate::network_lobby::PublicStats,
    /// What this node answers about public networks to whoever asks by key
    /// (`network_lobby::DirectoryBoard`).
    directory_board: crate::network_lobby::DirectoryBoard,
    /// The network's admission list, as this admin holds it: read from the
    /// admins' shared database when attached (`attach_shared`) and written
    /// back to it on every change. Off an admin it stays empty.
    admissions: Mutex<Vec<crate::network_lobby::AdmissionRecord>>,
    /// The admins' shared database of this network, on an admin
    /// (`crate::network_db::SharedStore`).
    shared: std::sync::RwLock<Option<Arc<crate::network_db::SharedStore>>>,
    /// Members no longer approved, waiting to be acted on (`take_unapproved`).
    unapproved: Mutex<Vec<String>>,
    /// The last list written to the shared database, to tell what changed.
    stored: Mutex<Vec<crate::network_lobby::AdmissionRecord>>,
    /// Nodes that left recently, kept off the member list for a while.
    departed: Mutex<HashMap<String, Instant>>,
    /// Departures heard on the lobby connection, waiting for the gateway to
    /// rotate the connection key (the transport task cannot push it itself).
    rotations: Mutex<Vec<String>>,
    rotation_wanted: tokio::sync::Notify,
    /// Lobby threads this principal erased on an approval, waiting for the
    /// transport task to tell the other admins (`ChatAction::LobbyClosed`).
    closed_threads: Mutex<Vec<String>>,
    /// When the threads nobody wrote in were last purged.
    threads_purged: Mutex<Option<Instant>>,
}

impl NetworkChat {
    pub fn new(
        database: Arc<crate::db::PomDb>,
        auth: Arc<RwLock<crate::config::Config>>,
        enabled: bool,
    ) -> (Arc<Self>, mpsc::Receiver<ChatOutbound>) {
        let (outbound, receiver) = mpsc::channel(32);
        let (writer, persist_rx) = std::sync::mpsc::sync_channel(256);
        let writer_database = database.clone();
        std::thread::Builder::new()
            .name("pom-network-chat-writer".into())
            .spawn(move || {
                while let Ok(PersistCommand::Action(action)) = persist_rx.recv() {
                    if let Err(error) = writer_database.append_network_chat(&action) {
                        eprintln!("network chat persistence failed: {error:#}");
                    }
                }
            })
            .ok();
        let (live, _) = broadcast::channel(256);
        (
            Arc::new(Self {
                database,
                auth,
                outbound,
                dropped: AtomicU64::new(0),
                enabled: std::sync::atomic::AtomicBool::new(enabled),
                live,
                writer,
                rate: Mutex::new(HashMap::new()),
                typing: Mutex::new(HashMap::new()),
                notices: Mutex::new(std::collections::VecDeque::new()),
                lobby_guests: Default::default(),
                public_stats: Default::default(),
                directory_board: Default::default(),
                admissions: Mutex::new(Vec::new()),
                shared: std::sync::RwLock::new(None),
                unapproved: Mutex::new(Vec::new()),
                stored: Mutex::new(Vec::new()),
                departed: Mutex::new(HashMap::new()),
                rotations: Mutex::new(Vec::new()),
                rotation_wanted: tokio::sync::Notify::new(),
                closed_threads: Mutex::new(Vec::new()),
                threads_purged: Mutex::new(None),
            }),
            receiver,
        )
    }

    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Release);
    }

    pub async fn node_is_blocked(&self, node_id: &str) -> bool {
        self.auth
            .read()
            .await
            .blocked_nodes
            .iter()
            .any(|blocked| blocked == node_id)
    }

    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    pub fn lobby_guests(&self) -> &crate::network_lobby::LobbyGuests {
        &self.lobby_guests
    }

    /// Whether the network currently accepts new members with `role`.
    pub async fn accepts_role(&self, role: crate::config::EnrollmentRole) -> bool {
        self.auth
            .read()
            .await
            .network
            .accepted_enrollments
            .0
            .contains(&role)
    }

    /// The connection key, relay keys and current settings that go into an
    /// admission grant.
    pub async fn grant_secrets(&self) -> (String, Vec<String>, crate::config::NetworkSettings) {
        let config = self.auth.read().await;
        let network = self
            .database
            .network_settings()
            .ok()
            .flatten()
            .unwrap_or_else(|| config.network.clone());
        (
            config.connection_key.clone(),
            config.relay_peers.clone(),
            network,
        )
    }

    /// Holds the admins' shared database from now on and reads the
    /// admission list from it.
    pub(crate) fn attach_shared(&self, store: Arc<crate::network_db::SharedStore>) {
        *self.shared.write().expect("shared lock") = Some(store);
        self.reload_admissions();
    }

    /// Lets go of the shared database (this node is no longer an admin) and
    /// forgets the list.
    pub(crate) fn detach_shared(&self) -> Option<Arc<crate::network_db::SharedStore>> {
        let store = self.shared.write().expect("shared lock").take();
        self.admissions.lock().expect("admissions lock").clear();
        store
    }

    pub(crate) fn shared(&self) -> Option<Arc<crate::network_db::SharedStore>> {
        self.shared.read().expect("shared lock").clone()
    }

    /// Reads the admission list again from the shared database, after rows
    /// from another admin were merged.
    pub(crate) fn reload_admissions(&self) {
        let Some(store) = self.shared() else { return };
        match store.db().admissions() {
            Ok(records) => {
                let before = std::mem::replace(&mut *self.admissions.lock().expect("admissions lock"), records.clone());
                self.note_unapproved(&before, &records);
                *self.stored.lock().expect("stored lock") = records;
            }
            Err(error) => tracing::warn!("could not read the admission list: {error:#}"),
        }
    }

    fn store_admissions(&self, records: &[crate::network_lobby::AdmissionRecord]) {
        let before = std::mem::replace(&mut *self.stored.lock().expect("stored lock"), records.to_vec());
        self.note_unapproved(&before, records);
        let Some(store) = self.shared() else { return };
        if let Err(error) = store.store_admissions(records) {
            tracing::warn!("could not write the admission list: {error:#}");
        }
    }

    /// Notes `now` as the last time each approved visitor in `seen` was live
    /// (`membership::VISITOR_EXPIRY_SECS`). Saved only when something moved
    /// by a minute or more, so a tick writes nothing while nothing changed.
    pub fn note_visitors_seen(&self, seen: &std::collections::HashSet<String>, now: i64) {
        let mut records = self.admissions.lock().expect("admissions lock");
        let mut changed = false;
        for record in records.iter_mut() {
            if record.status == crate::network_lobby::AdmissionStatus::Approved
                && record.role == crate::config::EnrollmentRole::Visitor
                && seen.contains(&record.node_id)
                && record.last_seen_at.is_none_or(|at| now - at >= 60)
            {
                record.last_seen_at = Some(now);
                changed = true;
            }
        }
        if changed {
            self.store_admissions(&records);
        }
    }

    pub fn admissions(&self) -> Vec<crate::network_lobby::AdmissionRecord> {
        self.admissions.lock().expect("admissions lock").clone()
    }

    pub fn admission_of(&self, node_id: &str) -> Option<crate::network_lobby::AdmissionRecord> {
        self.admissions
            .lock()
            .expect("admissions lock")
            .iter()
            .find(|record| record.node_id == node_id)
            .cloned()
    }

    /// Candidates whose request an admin already decided. The lobby leaves
    /// them out until they ask again (which makes them pending).
    pub fn decided_candidates(&self) -> std::collections::HashSet<String> {
        self.admissions()
            .into_iter()
            .filter(|record| record.status != crate::network_lobby::AdmissionStatus::Pending)
            .map(|record| record.node_id)
            .collect()
    }

    /// The role `node_id` was admitted with, while its admission is
    /// approved on the network's list (a ban or an expiry is a status of its
    /// own, so it ends the approval).
    pub fn admitted_role(&self, node_id: &str) -> Option<crate::config::EnrollmentRole> {
        self.admission_of(node_id)
            .filter(|record| record.status == crate::network_lobby::AdmissionStatus::Approved)
            .map(|record| record.role)
    }

    /// Whether the admission list approves any member.
    pub(crate) fn has_approved_members(&self) -> bool {
        self.admissions()
            .iter()
            .any(|record| record.status == crate::network_lobby::AdmissionStatus::Approved)
    }

    /// The machines that stopped being approved members since the last call,
    /// by a decision here or a row from another admin
    /// (`webui::network_sync::settle_changes` acts on them).
    pub(crate) fn take_unapproved(&self) -> Vec<String> {
        std::mem::take(&mut *self.unapproved.lock().expect("unapproved lock"))
    }

    fn note_unapproved(
        &self,
        before: &[crate::network_lobby::AdmissionRecord],
        after: &[crate::network_lobby::AdmissionRecord],
    ) {
        let approved = |records: &[crate::network_lobby::AdmissionRecord]| {
            records
                .iter()
                .filter(|record| record.status == crate::network_lobby::AdmissionStatus::Approved)
                .map(|record| record.node_id.clone())
                .collect::<std::collections::HashSet<_>>()
        };
        let now = approved(after);
        let gone: Vec<String> = approved(before).into_iter().filter(|id| !now.contains(id)).collect();
        if !gone.is_empty() {
            self.unapproved.lock().expect("unapproved lock").extend(gone);
        }
    }

    /// Records a candidate's request (`network_lobby::apply_admission_request`).
    pub fn request_admission(
        &self,
        node_id: &str,
        card: crate::network_lobby::LobbyCard,
        role: crate::config::EnrollmentRole,
    ) -> std::result::Result<crate::network_lobby::AdmissionStatus, &'static str> {
        let mut records = self.admissions.lock().expect("admissions lock");
        let status = crate::network_lobby::apply_admission_request(
            &mut records,
            node_id,
            card,
            role,
            chrono::Utc::now(),
        )?;
        self.store_admissions(&records);
        Ok(status)
    }

    /// Marks a worker's admission request as a validator's.
    pub fn set_admission_validator(&self, node_id: &str, validator: bool) {
        let mut records = self.admissions.lock().expect("admissions lock");
        if let Some(record) = records.iter_mut().find(|r| r.node_id == node_id) {
            if record.validator != validator {
                record.validator = validator;
                self.store_admissions(&records);
            }
        }
    }

    /// Marks a worker's admission request as asking for admin delegation.
    pub fn set_admission_admin_delegated(&self, node_id: &str, admin_delegated: bool) {
        let mut records = self.admissions.lock().expect("admissions lock");
        if let Some(record) = records.iter_mut().find(|r| r.node_id == node_id) {
            if record.admin_delegated != admin_delegated {
                record.admin_delegated = admin_delegated;
                self.store_admissions(&records);
            }
        }
    }

    /// Records the account a candidate's home statement names.
    pub fn set_admission_account(&self, node_id: &str, account: String) {
        let mut records = self.admissions.lock().expect("admissions lock");
        if let Some(record) = records.iter_mut().find(|r| r.node_id == node_id) {
            if record.account.as_deref() != Some(account.as_str()) {
                record.account = Some(account);
                self.store_admissions(&records);
            }
        }
    }

    /// Puts an admitted peer on the member list, when it is not there yet.
    /// The approved admission records are the list of nodes that may claim
    /// the network's key after a rotation; a member that joined before
    /// admission requests existed has no record, and without one it could
    /// not get back in. A node that just left is not put back.
    pub fn record_member(
        &self,
        node_id: &str,
        hostname: &str,
        role: crate::config::EnrollmentRole,
    ) -> bool {
        {
            let mut departed = self.departed.lock().expect("departed lock");
            departed.retain(|_, at| at.elapsed() < crate::network_lobby::DEPARTED_HOLD);
            if departed.contains_key(node_id) {
                return false;
            }
        }
        let mut records = self.admissions.lock().expect("admissions lock");
        if records.iter().any(|record| record.node_id == node_id) {
            return false;
        }
        if records.len() >= crate::network_lobby::ADMISSION_RECORDS {
            return false;
        }
        let now = chrono::Utc::now().to_rfc3339();
        records.push(crate::network_lobby::AdmissionRecord {
            account: None,
            validator: false,
            admin_delegated: false,
            last_seen_at: None,
            node_id: node_id.to_string(),
            card: crate::network_lobby::LobbyCard {
                hostname: hostname.to_string(),
                ..Default::default()
            }
            .sanitized(),
            role,
            status: crate::network_lobby::AdmissionStatus::Approved,
            requested_at: now.clone(),
            decided_at: Some(now),
        });
        self.store_admissions(&records);
        true
    }

    /// A member left: off the member list, and not put back by the upkeep
    /// while it is still fading out of the peer table.
    pub fn member_departed(&self, node_id: &str) {
        self.departed
            .lock()
            .expect("departed lock")
            .insert(node_id.to_string(), Instant::now());
        self.decide_admission(node_id, None);
    }

    /// Whether `node_id` said it was leaving within `DEPARTED_HOLD` and holds
    /// no approved admission since: no longer a member, whatever the peers
    /// table still shows of it.
    pub fn left_and_not_readmitted(&self, node_id: &str) -> bool {
        let left = {
            let mut departed = self.departed.lock().expect("departed lock");
            departed.retain(|_, at| at.elapsed() < crate::network_lobby::DEPARTED_HOLD);
            departed.contains_key(node_id)
        };
        left && !self
            .admission_of(node_id)
            .is_some_and(|record| record.status == crate::network_lobby::AdmissionStatus::Approved)
    }

    /// Asks the gateway to rotate the connection key because `node_id` left.
    pub fn request_rotation(&self, node_id: &str) {
        self.rotations
            .lock()
            .expect("rotations lock")
            .push(node_id.to_string());
        self.rotation_wanted.notify_one();
    }

    /// Waits for departures that need a rotation and hands them over.
    pub async fn rotations_wanted(&self) -> Vec<String> {
        loop {
            let pending = std::mem::take(&mut *self.rotations.lock().expect("rotations lock"));
            if !pending.is_empty() {
                return pending;
            }
            self.rotation_wanted.notified().await;
        }
    }

    /// An admin's decision. `None` forgets the request altogether. Returns
    /// whether a request of `node_id` existed.
    pub fn decide_admission(
        &self,
        node_id: &str,
        decision: Option<crate::network_lobby::AdmissionStatus>,
    ) -> bool {
        let mut records = self.admissions.lock().expect("admissions lock");
        let Some(index) = records.iter().position(|record| record.node_id == node_id) else {
            return false;
        };
        match decision {
            Some(status) => {
                records[index].status = status;
                records[index].decided_at = Some(chrono::Utc::now().to_rfc3339());
                // An approval starts the visitor's inactivity clock anew.
                if status == crate::network_lobby::AdmissionStatus::Approved {
                    records[index].last_seen_at = Some(chrono::Utc::now().timestamp());
                }
                // Approved or declined, the conversation was about a request
                // that no longer waits: the thread goes for every admin.
                if status != crate::network_lobby::AdmissionStatus::Pending {
                    self.close_thread(node_id);
                }
            }
            None => {
                records.remove(index);
            }
        }
        self.store_admissions(&records);
        true
    }

    /// Erases `candidate`'s lobby thread here and queues it for the other
    /// admins: once decided, what it said in the lobby is not kept.
    fn close_thread(&self, candidate: &str) {
        let room = crate::network_lobby::thread_room(candidate);
        if let Err(error) = self.database.delete_network_chat_room(&room) {
            tracing::warn!("could not erase the lobby thread of {candidate}: {error:#}");
        }
        self.closed_threads
            .lock()
            .expect("closed threads lock")
            .push(room);
    }

    /// The lobby threads closed since the last call.
    pub fn take_closed_threads(&self) -> Vec<String> {
        std::mem::take(&mut *self.closed_threads.lock().expect("closed threads lock"))
    }

    /// Erases the lobby threads nobody wrote in for `THREAD_TTL`, at most
    /// once every ten minutes.
    pub fn purge_stale_threads(&self) {
        {
            let mut last = self.threads_purged.lock().expect("threads purged lock");
            if last.is_some_and(|at| at.elapsed() < Duration::from_secs(600)) {
                return;
            }
            *last = Some(Instant::now());
        }
        let ttl = crate::network_lobby::THREAD_TTL.as_secs();
        if let Err(error) = self.database.purge_lobby_threads(ttl) {
            tracing::warn!("could not purge the lobby threads: {error:#}");
        }
    }

    /// Every lobby thread this node holds, oldest first.
    pub fn lobby_threads(&self, limit: usize) -> Result<Vec<ChatEvent>> {
        Ok(self
            .database
            .network_chat_lobby_threads(limit)?
            .into_iter()
            .map(ChatEvent::from)
            .collect())
    }

    pub fn directory_board(&self) -> &crate::network_lobby::DirectoryBoard {
        &self.directory_board
    }

    pub fn public_stats(&self) -> &crate::network_lobby::PublicStats {
        &self.public_stats
    }

    /// Whether this network publishes its models, node count and VRAM to
    /// non-members: a public network with the operator's switch set. It does
    /// not depend on the network Chat being on.
    pub async fn public_stats_enabled(&self) -> bool {
        let config = self.auth.read().await;
        config.network.public_stats
            && config.network.listing == crate::config::NetworkListing::Public
    }

    /// Whether this network has a lobby for non-members: any admission but
    /// Closed. A private network answers too: nobody lists it, and whoever
    /// was handed its trust document reaches the principal by key. It does
    /// not depend on the network Chat: with the Chat off the lobby still
    /// takes admission requests, and only its conversation is closed
    /// (`enabled`).
    pub async fn lobby_enabled(&self) -> bool {
        self.auth.read().await.network.admission != crate::config::Admission::Closed
    }

    /// Whether visitors take part in the network Chat
    /// (`NetworkSettings::chat_visitors`).
    pub async fn visitors_allowed(&self) -> bool {
        self.auth.read().await.network.chat_visitors
    }

    /// Whether an admission request is approved on arrival, with no admin
    /// deciding it (`Admission::Automatic`).
    pub async fn auto_approves(&self) -> bool {
        self.auth.read().await.network.admission
            == crate::config::Admission::Automatic
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ChatEvent> {
        self.live.subscribe()
    }

    pub fn typing_snapshot(&self) -> Vec<ChatEvent> {
        let now = Instant::now();
        let mut typing = self.typing.lock().expect("network chat typing lock");
        typing.retain(|_, (_, seen)| now.duration_since(*seen) < Duration::from_secs(3));
        typing.values().map(|(event, _)| event.clone()).collect()
    }

    /// Plugin notices received in the last 24 h, from oldest to newest.
    pub fn notice_snapshot(&self) -> Vec<ChatEvent> {
        let now = Instant::now();
        let mut notices = self.notices.lock().expect("network chat notices lock");
        notices.retain(|(_, seen)| now.duration_since(*seen) < NOTICE_TTL);
        notices.iter().map(|(event, _)| event.clone()).collect()
    }

    pub async fn submit(&self, request: ChatRequest) -> Result<ChatResponse> {
        let (reply, receiver) = oneshot::channel();
        self.outbound
            .try_send(ChatOutbound { request, reply })
            .map_err(|_| {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                anyhow::anyhow!("network Chat queue is full")
            })?;
        tokio::time::timeout(Duration::from_secs(5), receiver)
            .await
            .context("timed out waiting for the principal")?
            .context("the principal closed the network Chat send")
    }

    pub fn history(&self, room_id: &str, limit: usize) -> Result<Vec<ChatEvent>> {
        Ok(self
            .database
            .network_chat_messages(room_id, limit)?
            .into_iter()
            .map(ChatEvent::from)
            .collect())
    }

    /// Validates the original action on the principal. The `transport_node_id` was
    /// already bound to the endpoint id in discovery and its membership checked
    /// there, so a node cannot speak for another just by changing the JSON field.
    pub async fn validate_original(
        &self,
        action: &ChatAction,
        transport_node_id: &str,
    ) -> Result<()> {
        if !self.enabled() {
            anyhow::bail!("network_chat_disabled")
        }
        action.validate().map_err(|error| anyhow::anyhow!(error))?;
        // Presence is the principal's statement about a transport it
        // authenticated; a member never vouches for one.
        if matches!(action, ChatAction::LobbyPresence { .. }) {
            anyhow::bail!("lobby_presence_not_allowed")
        }
        // Closing a thread is the principal's act on an approval.
        if matches!(action, ChatAction::LobbyClosed { .. }) {
            anyhow::bail!("lobby_closed_not_allowed")
        }
        // Members answer a candidate in its thread; the bare lobby room only
        // carries presence.
        if action.room_id() == crate::network_lobby::LOBBY_ROOM {
            anyhow::bail!("lobby_room_invalid")
        }
        if action.sender_node_id() != transport_node_id {
            anyhow::bail!("sender_node_id_mismatch")
        }
        let blocked = self.auth.read().await.blocked_nodes.clone();
        if blocked.iter().any(|node| node == transport_node_id) {
            anyhow::bail!("node_blocked")
        }
        if !self.rate_allows(
            action.sender_node_id(),
            matches!(action, ChatAction::Typing { .. }),
        ) {
            anyhow::bail!("rate_limited")
        }
        Ok(())
    }

    pub fn accept(&self, action: ChatAction) -> Result<bool> {
        if !self.enabled() {
            return Ok(false);
        }
        action.validate().map_err(|error| anyhow::anyhow!(error))?;
        if matches!(action, ChatAction::Typing { .. }) {
            let event = ChatEvent::from_action(&action);
            let mut typing = self.typing.lock().expect("network chat typing lock");
            if action.is_typing() {
                typing.insert(
                    action.sender_node_id().to_string(),
                    (event.clone(), Instant::now()),
                );
            } else {
                typing.remove(action.sender_node_id());
            }
            let _ = self.live.send(event);
            return Ok(true);
        }
        if let ChatAction::LobbyPresence {
            sender_node_id,
            card,
            ..
        } = &action
        {
            self.lobby_guests
                .remember(sender_node_id, card.clone().sanitized());
            return Ok(true);
        }
        if let ChatAction::LobbyClosed { room_id, .. } = &action {
            self.database.delete_network_chat_room(room_id)?;
            let _ = self.live.send(ChatEvent::from_action(&action));
            return Ok(true);
        }
        if matches!(action, ChatAction::PluginNotice { .. }) {
            let event = ChatEvent::from_action(&action);
            let mut notices = self.notices.lock().expect("network chat notices lock");
            if notices
                .iter()
                .any(|(known, _)| known.message_id == event.message_id)
            {
                return Ok(true);
            }
            notices.push_back((event.clone(), Instant::now()));
            while notices.len() > NOTICE_CAPACITY {
                notices.pop_front();
            }
            let _ = self.live.send(event);
            return Ok(true);
        }
        self.writer
            .try_send(PersistCommand::Action(action.clone()))
            .map_err(|_| {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                anyhow::anyhow!("network Chat persistence queue is full")
            })?;
        let _ = self.live.send(ChatEvent::from_action(&action));
        Ok(true)
    }

    fn rate_allows(&self, node_id: &str, typing: bool) -> bool {
        let now = Instant::now();
        let mut windows = self.rate.lock().expect("network chat rate lock");
        let window = windows.entry(node_id.to_string()).or_insert(RateWindow {
            started: now,
            count: 0,
            typing_started: now,
            typing_count: 0,
        });
        if now.duration_since(window.started) >= Duration::from_secs(10) {
            window.started = now;
            window.count = 0;
        }
        if now.duration_since(window.typing_started) >= Duration::from_secs(1) {
            window.typing_started = now;
            window.typing_count = 0;
        }
        if typing {
            if window.typing_count >= 8 {
                return false;
            }
            window.typing_count += 1;
            true
        } else {
            if window.count >= 20 {
                return false;
            }
            window.count += 1;
            true
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct NetworkChatCodec;

async fn read_msg<T, R>(io: &mut R) -> std::io::Result<T>
where
    T: serde::de::DeserializeOwned,
    R: AsyncRead + Unpin + Send,
{
    let mut len_buf = [0_u8; 4];
    io.read_exact(&mut len_buf).await?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > NetworkChatLimits::FRAME_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "network chat frame exceeds the size bound",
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
    if data.len() > NetworkChatLimits::FRAME_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "network chat frame exceeds the size bound",
        ));
    }
    io.write_all(&(data.len() as u32).to_be_bytes()).await?;
    io.write_all(&data).await
}

#[async_trait]
impl Codec for NetworkChatCodec {
    const PROTOCOL: &'static str = NETWORK_CHAT_PROTOCOL;
    type Request = ChatRequest;
    type Response = ChatResponse;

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

#[cfg(test)]
#[derive(Debug, Clone)]
pub struct ChatQueue {
    sender: mpsc::Sender<ChatAction>,
    dropped: std::sync::Arc<AtomicU64>,
}

#[cfg(test)]
impl ChatQueue {
    pub fn with_capacity(capacity: usize) -> (Self, mpsc::Receiver<ChatAction>) {
        let (sender, receiver) = mpsc::channel(capacity);
        (
            Self {
                sender,
                dropped: std::sync::Arc::new(AtomicU64::new(0)),
            },
            receiver,
        )
    }

    pub fn try_push(&self, action: ChatAction) -> bool {
        match self.sender.try_send(action) {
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
}

// ── Remote memberships ───────────────────────────────────────────────────────
//
// Spec 2026-11-28, plan task 4.5: each remote membership has a Chat of its
// own, kept in `networks/<id>/chat.db`. This node is never a remote
// network's principal, so its Chat there only sends to that principal
// (`discovery`'s remote outbound) and keeps what that principal relays
// (`accept_membership_relay`).

type RemoteOutbound = (crate::memberships::NetworkId, ChatOutbound);

static REMOTE_CHATS: std::sync::LazyLock<
    std::sync::RwLock<HashMap<crate::memberships::NetworkId, Arc<NetworkChat>>>,
> = std::sync::LazyLock::new(Default::default);
static REMOTE_OUTBOUND: std::sync::OnceLock<mpsc::Sender<RemoteOutbound>> =
    std::sync::OnceLock::new();

/// Set once by the endpoint's loop, which sends each queued action to its
/// network's principal.
pub(crate) fn install_remote_outbound(sender: mpsc::Sender<RemoteOutbound>) {
    let _ = REMOTE_OUTBOUND.set(sender);
}

pub(crate) fn remote_chat(id: &crate::memberships::NetworkId) -> Option<Arc<NetworkChat>> {
    REMOTE_CHATS.read().ok()?.get(id).cloned()
}

pub(crate) fn remote_chats() -> Vec<(crate::memberships::NetworkId, Arc<NetworkChat>)> {
    REMOTE_CHATS
        .read()
        .map(|map| {
            map.iter()
                .map(|(id, chat)| (id.clone(), chat.clone()))
                .collect()
        })
        .unwrap_or_default()
}

/// Opens a membership's Chat: its own store, that network's config (its
/// Chat policy), its queue forwarded to the endpoint tagged with the network.
pub(crate) fn start_membership_chat(
    id: &crate::memberships::NetworkId,
    auth: Arc<RwLock<crate::config::Config>>,
) -> anyhow::Result<Arc<NetworkChat>> {
    if let Some(existing) = remote_chat(id) {
        return Ok(existing);
    }
    let path = crate::memberships::membership_dir(id).join("chat.db");
    let database = Arc::new(crate::db::PomDb::open(path)?);
    let (chat, mut queue) = NetworkChat::new(database, auth, true);
    let network = id.clone();
    tokio::spawn(async move {
        while let Some(outbound) = queue.recv().await {
            match REMOTE_OUTBOUND.get() {
                Some(sender) => {
                    if let Err(error) = sender.send((network.clone(), outbound)).await {
                        let (_, outbound) = error.0;
                        let _ = outbound
                            .reply
                            .send(ChatResponse::rejected("endpoint_unavailable"));
                    }
                }
                None => {
                    let _ = outbound
                        .reply
                        .send(ChatResponse::rejected("endpoint_unavailable"));
                }
            }
        }
    });
    if let Ok(mut map) = REMOTE_CHATS.write() {
        map.insert(id.clone(), chat.clone());
    }
    Ok(chat)
}

/// Closes a membership's Chat (leave or ban). Its store stays on disk.
pub(crate) fn stop_membership_chat(id: &crate::memberships::NetworkId) {
    if let Ok(mut map) = REMOTE_CHATS.write() {
        map.remove(id);
    }
}

impl NetworkChat {
    /// The store this Chat keeps its messages and files in.
    pub(crate) fn store(&self) -> &Arc<crate::db::PomDb> {
        &self.database
    }
}

/// Test hook: a membership Chat on a store of the test's own.
#[cfg(test)]
pub(crate) fn insert_remote_chat_for_test(
    id: &crate::memberships::NetworkId,
    database: Arc<crate::db::PomDb>,
    auth: Arc<RwLock<crate::config::Config>>,
) -> Arc<NetworkChat> {
    let (chat, _queue) = NetworkChat::new(database, auth, true);
    REMOTE_CHATS
        .write()
        .unwrap()
        .insert(id.clone(), chat.clone());
    chat
}
