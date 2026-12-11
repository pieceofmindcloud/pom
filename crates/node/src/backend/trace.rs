//! The event trace: what moved between the plugins, the Chat and the voice
//! assistant, kept in `pom.db` (`event_trace`) so a run that went twice can be
//! followed after the fact.
//!
//! The node records, as it happens:
//!
//! - `plugin.event` - an event a plugin published (`POST /api/plugin-host/event`)
//!   and how many MCP sessions (open Chats) it reached;
//! - `plugin.message` - a message from one plugin to another
//!   (`POST /api/plugin-host/message`);
//! - `tool.call` / `tool.result` - a plugin MCP tool call (from the Chat, an
//!   MCP client or another plugin), its arguments, caller, outcome and time.
//!
//! The browser adds what only it sees, through `POST /api/ui/trace`: the
//! Chat's turns and the events each Chat took or set aside (`source: "chat"`),
//! and a voice assistant's transcripts, commands and replies (`source:
//! "plugin:jarvis"`, say). `GET /api/ui/trace` reads it back, newest last.
//!
//! Recording never blocks the caller: entries go to a bounded queue drained
//! by one writer thread, and a full queue drops the entry. The table keeps
//! the last [`KEEP_ROWS`] entries.

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use rusqlite::params;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::mpsc::{sync_channel, SyncSender, TrySendError};
use std::sync::{Arc, OnceLock};

use crate::gateway::GatewayState;

pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS event_trace (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        at_ms INTEGER NOT NULL,
        source TEXT NOT NULL,
        kind TEXT NOT NULL,
        session TEXT NOT NULL DEFAULT '',
        summary TEXT NOT NULL DEFAULT '',
        payload TEXT NOT NULL DEFAULT 'null'
    );
    CREATE INDEX IF NOT EXISTS event_trace_at ON event_trace(at_ms);
";

/// How many entries the table keeps.
pub(crate) const KEEP_ROWS: i64 = 50_000;
/// Entries waiting for the writer; more are dropped.
const QUEUE: usize = 4096;
/// The longest payload kept, in bytes of JSON; longer ones are cut.
const MAX_PAYLOAD: usize = 64 * 1024;
const MAX_SUMMARY: usize = 2000;
/// The writer prunes after this many inserts.
const PRUNE_EVERY: u32 = 500;

#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub at_ms: i64,
    pub source: String,
    pub kind: String,
    pub session: String,
    pub summary: String,
    pub payload: Value,
}

static WRITER: OnceLock<SyncSender<Entry>> = OnceLock::new();

/// Starts the writer over `db`. Called once at startup; later calls do nothing.
pub(crate) fn install(db: Arc<crate::db::PomDb>) {
    WRITER.get_or_init(|| {
        let (sender, receiver) = sync_channel::<Entry>(QUEUE);
        let spawned = std::thread::Builder::new()
            .name("pom-event-trace".into())
            .spawn(move || {
                let mut since_prune = 0u32;
                while let Ok(entry) = receiver.recv() {
                    if let Err(error) = insert(&db, &entry) {
                        tracing::debug!(%error, "event trace: entry not written");
                    }
                    since_prune += 1;
                    if since_prune >= PRUNE_EVERY {
                        since_prune = 0;
                        let _ = prune(&db, KEEP_ROWS);
                    }
                }
            });
        if let Err(error) = spawned {
            tracing::warn!(%error, "event trace: writer not started");
        }
        sender
    });
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn cut(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// A payload as stored: its JSON, cut to [`MAX_PAYLOAD`] (then a string).
fn stored_payload(payload: &Value) -> String {
    let text = payload.to_string();
    if text.len() <= MAX_PAYLOAD {
        text
    } else {
        Value::String(cut(&text, MAX_PAYLOAD)).to_string()
    }
}

/// Records one entry, without waiting. Nothing happens before [`install`].
pub(crate) fn record(source: &str, kind: &str, session: &str, summary: &str, payload: Value) {
    let Some(writer) = WRITER.get() else { return };
    let entry = Entry {
        at_ms: now_ms(),
        source: cut(source, 80),
        kind: cut(kind, 80),
        session: cut(session, 200),
        summary: cut(summary, MAX_SUMMARY),
        payload,
    };
    match writer.try_send(entry) {
        Ok(()) | Err(TrySendError::Disconnected(_)) => {}
        Err(TrySendError::Full(_)) => tracing::debug!("event trace: queue full, entry dropped"),
    }
}

pub(crate) fn insert(db: &crate::db::PomDb, entry: &Entry) -> anyhow::Result<()> {
    db.with_write("event trace", |c| {
        c.execute(
            "INSERT INTO event_trace(at_ms, source, kind, session, summary, payload) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                entry.at_ms,
                entry.source,
                entry.kind,
                entry.session,
                entry.summary,
                stored_payload(&entry.payload)
            ],
        )?;
        Ok(())
    })
}

pub(crate) fn prune(db: &crate::db::PomDb, keep: i64) -> anyhow::Result<()> {
    db.with_write("event trace prune", |c| {
        c.execute(
            "DELETE FROM event_trace WHERE id <= (SELECT COALESCE(MAX(id), 0) FROM event_trace) - ?1",
            params![keep],
        )?;
        Ok(())
    })
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct TraceQuery {
    /// Only entries after this id (the `latest` of the last read).
    after: Option<i64>,
    /// At most this many (default 200, at most 2000): the newest ones.
    limit: Option<i64>,
    /// Only this source (`plugin:openmausbot`, `chat`, ...).
    source: Option<String>,
    /// Only kinds starting with this (`tool.`, `plugin.event`).
    kind: Option<String>,
}

pub(crate) fn read(db: &crate::db::PomDb, query: &TraceQuery) -> anyhow::Result<Vec<Value>> {
    let limit = query.limit.unwrap_or(200).clamp(1, 2000);
    let after = query.after.unwrap_or(0);
    let source = query.source.clone().unwrap_or_default();
    let kind = query.kind.clone().unwrap_or_default();
    db.with_read("event trace read", |c| {
        let mut stmt = c.prepare(
            "SELECT id, at_ms, source, kind, session, summary, payload FROM event_trace
             WHERE id > ?1 AND (?2 = '' OR source = ?2) AND (?3 = '' OR substr(kind, 1, length(?3)) = ?3)
             ORDER BY id DESC LIMIT ?4",
        )?;
        let mut rows = stmt
            .query_map(params![after, source, kind, limit], |row| {
                let payload: String = row.get(6)?;
                Ok(json!({
                    "id": row.get::<_, i64>(0)?,
                    "at_ms": row.get::<_, i64>(1)?,
                    "source": row.get::<_, String>(2)?,
                    "kind": row.get::<_, String>(3)?,
                    "session": row.get::<_, String>(4)?,
                    "summary": row.get::<_, String>(5)?,
                    "payload": serde_json::from_str::<Value>(&payload).unwrap_or(Value::Null),
                }))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.reverse();
        Ok(rows)
    })
}

fn refused(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

/// `GET /api/ui/trace?after=&limit=&source=&kind=`: `{entries, latest}`,
/// oldest first; `latest` is the id to pass as `after` next time.
pub(crate) async fn list(
    State(state): State<GatewayState>,
    Query(query): Query<TraceQuery>,
) -> Response {
    match read(&state.database, &query) {
        Ok(entries) => {
            let latest = entries
                .last()
                .and_then(|entry| entry["id"].as_i64())
                .unwrap_or(query.after.unwrap_or(0));
            Json(json!({ "entries": entries, "latest": latest })).into_response()
        }
        Err(error) => refused(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct NewEntry {
    source: String,
    kind: String,
    #[serde(default)]
    session: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    payload: Value,
}

/// A source or a kind the browser may write: short, plain.
fn valid_label(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 80
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':'))
}

/// `POST /api/ui/trace` `{source, kind, session?, summary?, payload?}` or a
/// list of them (at most 50): what the Chat and the plugin screens see.
pub(crate) async fn append(State(state): State<GatewayState>, Json(body): Json<Value>) -> Response {
    let items = match body {
        Value::Array(items) => items,
        other => vec![other],
    };
    if items.len() > 50 {
        return refused(StatusCode::PAYLOAD_TOO_LARGE, "at most 50 entries at once");
    }
    let mut entries = Vec::with_capacity(items.len());
    for item in items {
        let Ok(entry) = serde_json::from_value::<NewEntry>(item) else {
            return refused(
                StatusCode::BAD_REQUEST,
                "an entry needs a source and a kind",
            );
        };
        if !valid_label(&entry.source) || !valid_label(&entry.kind) {
            return refused(
                StatusCode::BAD_REQUEST,
                "source and kind are short plain labels",
            );
        }
        entries.push(entry);
    }
    let count = entries.len();
    for entry in entries {
        // straight to the table: the browser's entries are few, and the
        // writer may not run in a test bench
        let written = insert(
            &state.database,
            &Entry {
                at_ms: now_ms(),
                source: entry.source,
                kind: entry.kind,
                session: cut(&entry.session, 200),
                summary: cut(&entry.summary, MAX_SUMMARY),
                payload: entry.payload,
            },
        );
        if let Err(error) = written {
            return refused(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string());
        }
    }
    (StatusCode::ACCEPTED, Json(json!({ "written": count }))).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> (tempfile::TempDir, crate::db::PomDb) {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::PomDb::open(dir.path().join("pom.db")).unwrap();
        (dir, db)
    }

    fn entry(source: &str, kind: &str, payload: Value) -> Entry {
        Entry {
            at_ms: 1,
            source: source.into(),
            kind: kind.into(),
            session: String::new(),
            summary: String::new(),
            payload,
        }
    }

    #[test]
    fn entries_are_read_back_oldest_first_and_filtered() {
        let (_dir, db) = db();
        insert(
            &db,
            &entry(
                "plugin:openmausbot",
                "plugin.event",
                json!({"type": "run.finished"}),
            ),
        )
        .unwrap();
        insert(
            &db,
            &entry(
                "plugin:openmausbot",
                "tool.call",
                json!({"name": "openmausbot.run"}),
            ),
        )
        .unwrap();
        insert(&db, &entry("chat", "chat.turn", json!({}))).unwrap();
        let all = read(&db, &TraceQuery::default()).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[0]["kind"], "plugin.event");
        assert_eq!(all[0]["payload"]["type"], "run.finished");
        let tools = read(
            &db,
            &TraceQuery {
                kind: Some("tool.".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(tools.len(), 1);
        let chat = read(
            &db,
            &TraceQuery {
                source: Some("chat".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(chat.len(), 1);
        let after = read(
            &db,
            &TraceQuery {
                after: all[1]["id"].as_i64(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0]["kind"], "chat.turn");
    }

    #[test]
    fn the_table_keeps_only_the_newest_entries() {
        let (_dir, db) = db();
        for i in 0..10 {
            insert(&db, &entry("chat", "chat.turn", json!(i))).unwrap();
        }
        prune(&db, 4).unwrap();
        let left = read(&db, &TraceQuery::default()).unwrap();
        assert_eq!(left.len(), 4);
        assert_eq!(left[0]["payload"], 6);
    }

    #[test]
    fn a_long_payload_is_cut() {
        let long = "x".repeat(MAX_PAYLOAD * 2);
        let stored = stored_payload(&json!({ "text": long }));
        assert!(stored.len() <= MAX_PAYLOAD + 16);
        assert!(serde_json::from_str::<Value>(&stored).unwrap().is_string());
    }

    #[test]
    fn the_browser_writes_plain_labels_only() {
        assert!(valid_label("plugin:jarvis"));
        assert!(valid_label("jarvis.heard"));
        assert!(!valid_label(""));
        assert!(!valid_label("a b"));
        assert!(!valid_label("<script>"));
    }
}
