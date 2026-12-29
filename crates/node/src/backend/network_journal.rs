//! The network journal: one timeline per network this machine belongs to or
//! asked to join, for the operator to read what happened there and when -
//! the join and its approval, the vouch the admins renew, admins coming in
//! and out of sight, trust document changes, revocations, expiry, bans, key
//! renewals and the errors met on the way. Kept in `pom.db`
//! (`network_journal`), keyed by the network id (the anchor's fingerprint,
//! `memberships::NetworkId`), and read by `GET /api/ui/memberships/journal/:id`.
//!
//! An entry that repeats the newest one of its network (same kind and
//! summary) within [`REPEAT_WINDOW_MS`] is folded into it: `repeats` counts
//! the extra times and `last_at_ms` moves, so a check that fails every
//! minute is one line, not a thousand. Each network keeps its newest
//! [`KEEP_PER_NETWORK`] entries.
//!
//! The journal is the local operator's alone, like the memberships: nothing
//! in it leaves the machine.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::{Arc, OnceLock};

use crate::gateway::GatewayState;

pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS network_journal (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        network_id TEXT NOT NULL,
        at_ms INTEGER NOT NULL,
        last_at_ms INTEGER NOT NULL,
        repeats INTEGER NOT NULL DEFAULT 0,
        level TEXT NOT NULL,
        kind TEXT NOT NULL,
        summary TEXT NOT NULL DEFAULT '',
        detail TEXT NOT NULL DEFAULT 'null'
    );
    CREATE INDEX IF NOT EXISTS network_journal_network ON network_journal(network_id, id);
";

/// Entries each network keeps.
pub(crate) const KEEP_PER_NETWORK: i64 = 2000;
/// How long a repeated entry is folded into the previous one.
pub(crate) const REPEAT_WINDOW_MS: i64 = 6 * 60 * 60 * 1000;
const MAX_SUMMARY: usize = 2000;
const MAX_DETAIL: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Level {
    Info,
    Warn,
    Error,
}

impl Level {
    fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

static DATABASE: OnceLock<Arc<crate::db::PomDb>> = OnceLock::new();

/// Keeps `db` for [`record`]. Called once at startup.
pub(crate) fn install(db: Arc<crate::db::PomDb>) {
    let _ = DATABASE.set(db);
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

fn stored_detail(detail: &Value) -> String {
    let text = detail.to_string();
    if text.len() <= MAX_DETAIL {
        text
    } else {
        Value::String(cut(&text, MAX_DETAIL)).to_string()
    }
}

/// Writes one entry into `db`, folding it into the newest entry of the
/// network when it repeats it. Returns the id written or updated.
pub(crate) fn insert(
    db: &crate::db::PomDb,
    network_id: &str,
    at_ms: i64,
    level: Level,
    kind: &str,
    summary: &str,
    detail: &Value,
) -> anyhow::Result<i64> {
    let summary = cut(summary, MAX_SUMMARY);
    let detail = stored_detail(detail);
    db.with_write("network journal", |c| {
        let newest: Option<(i64, String, String, i64)> = c
            .query_row(
                "SELECT id, kind, summary, last_at_ms FROM network_journal
                 WHERE network_id = ?1 ORDER BY id DESC LIMIT 1",
                params![network_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        if let Some((id, last_kind, last_summary, last_at)) = newest {
            if last_kind == kind && last_summary == summary && at_ms - last_at <= REPEAT_WINDOW_MS {
                c.execute(
                    "UPDATE network_journal SET repeats = repeats + 1, last_at_ms = ?2, detail = ?3 WHERE id = ?1",
                    params![id, at_ms.max(last_at), detail],
                )?;
                return Ok(id);
            }
        }
        c.execute(
            "INSERT INTO network_journal(network_id, at_ms, last_at_ms, repeats, level, kind, summary, detail)
             VALUES (?1, ?2, ?2, 0, ?3, ?4, ?5, ?6)",
            params![network_id, at_ms, level.as_str(), kind, summary, detail],
        )?;
        let id = c.last_insert_rowid();
        c.execute(
            "DELETE FROM network_journal WHERE network_id = ?1 AND id <= (
                 SELECT id FROM network_journal WHERE network_id = ?1
                 ORDER BY id DESC LIMIT 1 OFFSET ?2)",
            params![network_id, KEEP_PER_NETWORK],
        )?;
        Ok(id)
    })
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn write(db: &crate::db::PomDb, network_id: &str, level: Level, kind: &str, summary: &str, detail: Value) {
    if network_id.is_empty() {
        return;
    }
    if let Err(error) = insert(db, network_id, now_ms(), level, kind, summary, &detail) {
        tracing::debug!(%error, "network journal: entry not written");
    }
}

/// Records an entry for `network_id` in the database installed at startup.
/// Nothing happens before [`install`].
pub(crate) fn record(network_id: &str, level: Level, kind: &str, summary: &str, detail: Value) {
    if let Some(db) = DATABASE.get() {
        write(db, network_id, level, kind, summary, detail);
    }
}

/// The network a gateway state serves: the own one, or a membership's
/// when the state was built for it (`GatewayState::for_membership`).
pub(crate) fn network_of(state: &GatewayState) -> String {
    crate::memberships::NetworkId::of_document(&state.admin_trust.document())
        .as_str()
        .to_string()
}

/// Records an entry for the network `state` serves, in its database.
pub(crate) fn note(state: &GatewayState, level: Level, kind: &str, summary: &str, detail: Value) {
    write(&state.database, &network_of(state), level, kind, summary, detail);
}

/// Records an entry for `network_id` in `state`'s database.
pub(crate) fn note_in(
    state: &GatewayState,
    network_id: &str,
    level: Level,
    kind: &str,
    summary: &str,
    detail: Value,
) {
    write(&state.database, network_id, level, kind, summary, detail);
}

/// The kinds the bell shows as well (`GET /api/ui/memberships/notices`):
/// what a network's admins changed about this machine's standing there, which
/// a member would otherwise only notice by its effects, and a discovery
/// failure that lasts or its recovery (`discovery_log::spawn_discovery_alerts`).
pub(crate) const NOTICE_KINDS: &[&str] = &[
    "settings.changed",
    "access.deployments",
    "standing.consume",
    "discovery.pkarr",
    "discovery.relay",
    "discovery.directory",
    // Visitor verification (spec 11): a check that failed, and an entry node
    // that did not hand an answer's material over.
    "verification_failed",
    "verification_missing",
    // On the principal: a visitor reported a failed check (spec 6).
    "answer_reported",
];
/// How far back the notices go.
pub(crate) const NOTICE_WINDOW_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// The notice entries of every network newer than `since_ms`, newest first,
/// each with its `network_id`.
pub(crate) fn read_notices(db: &crate::db::PomDb, since_ms: i64) -> anyhow::Result<Vec<Value>> {
    let kinds = serde_json::to_string(NOTICE_KINDS)?;
    db.with_read("network journal notices", |c| {
        let mut stmt = c.prepare(
            "SELECT id, network_id, at_ms, last_at_ms, repeats, level, kind, summary, detail FROM network_journal
             WHERE last_at_ms > ?1 AND kind IN (SELECT value FROM json_each(?2))
             ORDER BY id DESC LIMIT 100",
        )?;
        let rows = stmt
            .query_map(params![since_ms, kinds], |row| {
                let detail: String = row.get(8)?;
                Ok(json!({
                    "id": row.get::<_, i64>(0)?,
                    "network_id": row.get::<_, String>(1)?,
                    "at_ms": row.get::<_, i64>(2)?,
                    "last_at_ms": row.get::<_, i64>(3)?,
                    "repeats": row.get::<_, i64>(4)?,
                    "level": row.get::<_, String>(5)?,
                    "kind": row.get::<_, String>(6)?,
                    "summary": row.get::<_, String>(7)?,
                    "detail": serde_json::from_str::<Value>(&detail).unwrap_or(Value::Null),
                }))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

/// `GET /api/ui/memberships/notices` - the notice entries of the last week,
/// every network, newest first, each with the network's name as this machine
/// knows it: `{notices}`. The browser keeps which it showed and dismissed.
pub(crate) async fn notices(
    _auth: crate::auth::ConnectionAuth,
    State(state): State<GatewayState>,
) -> Response {
    let since = chrono::Utc::now().timestamp_millis() - NOTICE_WINDOW_MS;
    let mut entries = match read_notices(&state.database, since) {
        Ok(entries) => entries,
        Err(error) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": error.to_string() })),
            )
                .into_response()
        }
    };
    let own = network_of(&state);
    let config = state.auth.read().await;
    for entry in &mut entries {
        let id = entry["network_id"].as_str().unwrap_or_default().to_string();
        let name = if id == own {
            Some(config.network.public_name.clone())
        } else {
            config
                .memberships
                .remote
                .iter()
                .find(|m| m.network_id.as_str() == id)
                .map(|m| crate::openai::memberships_label(&config.memberships, m))
                .or_else(|| {
                    config
                        .memberships
                        .ended
                        .iter()
                        .find(|m| m.network_id.as_str() == id)
                        .map(|m| m.name.clone())
                })
        };
        entry["network_name"] = json!(name
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| crate::network::short(&id).to_string()));
    }
    Json(json!({ "notices": entries })).into_response()
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct JournalQuery {
    /// Only entries older than this id (paging back).
    before: Option<i64>,
    /// At most this many, the newest first (default 200, at most 1000).
    limit: Option<i64>,
}

pub(crate) fn read(
    db: &crate::db::PomDb,
    network_id: &str,
    query: &JournalQuery,
) -> anyhow::Result<Vec<Value>> {
    let limit = query.limit.unwrap_or(200).clamp(1, 1000);
    let before = query.before.unwrap_or(i64::MAX);
    db.with_read("network journal read", |c| {
        let mut stmt = c.prepare(
            "SELECT id, at_ms, last_at_ms, repeats, level, kind, summary, detail FROM network_journal
             WHERE network_id = ?1 AND id < ?2 ORDER BY id DESC LIMIT ?3",
        )?;
        let rows = stmt
            .query_map(params![network_id, before, limit], |row| {
                let detail: String = row.get(7)?;
                Ok(json!({
                    "id": row.get::<_, i64>(0)?,
                    "at_ms": row.get::<_, i64>(1)?,
                    "last_at_ms": row.get::<_, i64>(2)?,
                    "repeats": row.get::<_, i64>(3)?,
                    "level": row.get::<_, String>(4)?,
                    "kind": row.get::<_, String>(5)?,
                    "summary": row.get::<_, String>(6)?,
                    "detail": serde_json::from_str::<Value>(&detail).unwrap_or(Value::Null),
                }))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

/// `GET /api/ui/memberships/journal/:id?before=&limit=` - that network's
/// timeline, the newest entry first: `{network_id, entries}`. Local only,
/// like every memberships route.
pub(crate) async fn list(
    _auth: crate::auth::ConnectionAuth,
    State(state): State<GatewayState>,
    Path(id): Path<String>,
    Query(query): Query<JournalQuery>,
) -> Response {
    let id = id.trim();
    if id.is_empty() || id.len() > 128 {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "a network id is needed" })),
        )
            .into_response();
    }
    match read(&state.database, id, &query) {
        Ok(entries) => Json(json!({ "network_id": id, "entries": entries })).into_response(),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": error.to_string() })),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> (tempfile::TempDir, crate::db::PomDb) {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::PomDb::open(dir.path().join("pom.db")).unwrap();
        (dir, db)
    }

    #[test]
    fn each_network_reads_its_own_entries_newest_first() {
        let (_dir, db) = db();
        insert(&db, "a", 1, Level::Info, "join.admitted", "admitted", &json!({})).unwrap();
        insert(&db, "b", 2, Level::Warn, "admin.lost", "no admin", &json!({})).unwrap();
        insert(&db, "a", 3, Level::Error, "membership.ended", "expired", &json!({"reason": "expired"})).unwrap();
        let a = read(&db, "a", &JournalQuery::default()).unwrap();
        assert_eq!(a.len(), 2);
        assert_eq!(a[0]["kind"], "membership.ended");
        assert_eq!(a[0]["level"], "error");
        assert_eq!(a[0]["detail"]["reason"], "expired");
        assert_eq!(a[1]["kind"], "join.admitted");
        let older = read(&db, "a", &JournalQuery { before: a[0]["id"].as_i64(), limit: None }).unwrap();
        assert_eq!(older.len(), 1);
        assert_eq!(read(&db, "b", &JournalQuery::default()).unwrap().len(), 1);
    }

    #[test]
    fn a_repeated_entry_is_folded_into_the_newest_one() {
        let (_dir, db) = db();
        insert(&db, "a", 1_000, Level::Warn, "principal.unreachable", "no answer", &json!({})).unwrap();
        insert(&db, "a", 61_000, Level::Warn, "principal.unreachable", "no answer", &json!({})).unwrap();
        insert(&db, "a", 121_000, Level::Warn, "principal.unreachable", "no answer", &json!({})).unwrap();
        let entries = read(&db, "a", &JournalQuery::default()).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["repeats"], 2);
        assert_eq!(entries[0]["at_ms"], 1_000);
        assert_eq!(entries[0]["last_at_ms"], 121_000);
        // Something else in between starts a new line.
        insert(&db, "a", 122_000, Level::Info, "admin.seen", "admin back", &json!({})).unwrap();
        insert(&db, "a", 123_000, Level::Warn, "principal.unreachable", "no answer", &json!({})).unwrap();
        assert_eq!(read(&db, "a", &JournalQuery::default()).unwrap().len(), 3);
        // And so does a repeat past the window.
        insert(&db, "a", 123_000 + REPEAT_WINDOW_MS + 1, Level::Warn, "principal.unreachable", "no answer", &json!({})).unwrap();
        assert_eq!(read(&db, "a", &JournalQuery::default()).unwrap().len(), 4);
    }

    #[test]
    fn notices_are_the_notice_kinds_of_every_network_in_the_window() {
        let (_dir, db) = db();
        insert(&db, "a", 1_000, Level::Info, "settings.changed", "privacy off", &json!({})).unwrap();
        insert(&db, "b", 2_000, Level::Info, "standing.consume", "may use models", &json!({})).unwrap();
        insert(&db, "b", 3_000, Level::Info, "admin.seen", "admin back", &json!({})).unwrap();
        insert(&db, "c", 10, Level::Info, "access.deployments", "too old", &json!({})).unwrap();
        let notices = read_notices(&db, 500).unwrap();
        let kinds: Vec<_> = notices.iter().map(|n| (n["network_id"].as_str().unwrap(), n["kind"].as_str().unwrap())).collect();
        assert_eq!(kinds, vec![("b", "standing.consume"), ("a", "settings.changed")]);
    }

    #[test]
    fn each_network_keeps_only_its_newest_entries() {
        let (_dir, db) = db();
        insert(&db, "b", 0, Level::Info, "keep", "other network", &json!({})).unwrap();
        for i in 0..(KEEP_PER_NETWORK + 5) {
            insert(&db, "a", i, Level::Info, "tick", &format!("entry {i}"), &json!({})).unwrap();
        }
        let entries = read(&db, "a", &JournalQuery { before: None, limit: Some(1000) }).unwrap();
        assert_eq!(entries[0]["summary"], format!("entry {}", KEEP_PER_NETWORK + 4));
        let count: i64 = db
            .with_read("count", |c| {
                Ok(c.query_row("SELECT COUNT(*) FROM network_journal WHERE network_id = 'a'", [], |r| r.get(0))?)
            })
            .unwrap();
        assert_eq!(count, KEEP_PER_NETWORK);
        assert_eq!(read(&db, "b", &JournalQuery::default()).unwrap().len(), 1);
    }
}
