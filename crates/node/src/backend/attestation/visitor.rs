//! The visitor's side: the stamps it received and what it learns of them
//! (visitor verification spec, 3, 5 and 11).

use super::stamp::{self, StampClaims};
use anyhow::Result;
use rusqlite::params;

/// The last `"stamp":"<token>"` in an answer's tail, as `x_pom.stamp` carries it.
pub(crate) fn last_stamp(text: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(text);
    let start = text.rfind("\"stamp\":\"")? + "\"stamp\":\"".len();
    let end = text[start..].find('"')? + start;
    let token = &text[start..end];
    (!token.is_empty()).then(|| token.to_string())
}

/// One stamp this machine received, as it keeps it.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub(crate) struct KeptStamp {
    pub(crate) rid: String,
    pub(crate) network_id: String,
    pub(crate) entry: String,
    pub(crate) model: String,
    pub(crate) stamp: String,
    pub(crate) received: String,
    pub(crate) created_at: i64,
    pub(crate) asked_at: Option<i64>,
    pub(crate) outcome: Option<String>,
    pub(crate) detail: Option<String>,
    pub(crate) checked_at: Option<i64>,
    pub(crate) decoy: bool,
    /// When the principal took this answer's report, if it failed.
    pub(crate) reported_at: Option<i64>,
    /// Why the principal refused the report, when it did.
    pub(crate) report_note: Option<String>,
}

/// Keeps a stamp the answer carried, once its signature holds, with the
/// text received (capped at `stamp::RECEIVED_CAP`). A stamp for another
/// machine is not kept.
pub(crate) fn keep(
    db: &crate::db::PomDb,
    network_id: &str,
    own_node: &str,
    token: &str,
    received: &[u8],
) -> Result<Option<StampClaims>> {
    let claims = stamp::open(token)?;
    if claims.visitor != own_node {
        return Ok(None);
    }
    let received = &received[..received.len().min(stamp::RECEIVED_CAP)];
    let received = String::from_utf8_lossy(received).into_owned();
    db.with_write("answer stamp", |c| {
        c.execute(
            "INSERT OR IGNORE INTO answer_stamps(rid, network_id, entry, model, stamp, received, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                claims.rid,
                network_id,
                claims.entry,
                claims.model.label,
                token,
                received,
                claims.t
            ],
        )?;
        Ok(())
    })?;
    Ok(Some(claims))
}

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<KeptStamp> {
    Ok(KeptStamp {
        rid: r.get(0)?,
        network_id: r.get(1)?,
        entry: r.get(2)?,
        model: r.get(3)?,
        stamp: r.get(4)?,
        received: r.get(5)?,
        created_at: r.get(6)?,
        asked_at: r.get(7)?,
        outcome: r.get(8)?,
        detail: r.get(9)?,
        checked_at: r.get(10)?,
        decoy: r.get::<_, i64>(11)? != 0,
        reported_at: r.get(12)?,
        report_note: r.get(13)?,
    })
}

const COLUMNS: &str = "rid, network_id, entry, model, stamp, received, created_at, asked_at, outcome, detail, checked_at, decoy, reported_at, report_note";

/// The stamps of `network_id` received at or after `since`, newest first.
pub(crate) fn stamps_of(
    db: &crate::db::PomDb,
    network_id: &str,
    since: i64,
) -> Result<Vec<KeptStamp>> {
    db.with_read("answer stamps", |c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLUMNS} FROM answer_stamps WHERE network_id = ?1 AND created_at >= ?2 ORDER BY created_at DESC"
        ))?;
        let rows = stmt
            .query_map(params![network_id, since], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

pub(crate) fn stamp_by_rid(db: &crate::db::PomDb, rid: &str) -> Result<Option<KeptStamp>> {
    db.with_read("answer stamp", |c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLUMNS} FROM answer_stamps WHERE rid = ?1"
        ))?;
        let mut rows = stmt.query_map(params![rid], row)?;
        Ok(rows.next().transpose()?)
    })
}

/// Outcomes the principal is told of (visitor verification spec, 6).
pub(crate) const REPORTED_OUTCOMES: [&str; 3] = ["fail", "tampered", "missing"];

/// Records what happened to a stamp: asked, then its outcome. The material
/// stays for a failure, which the report carries to the principal.
pub(crate) fn set_outcome(
    db: &crate::db::PomDb,
    rid: &str,
    outcome: &str,
    detail: &str,
    decoy: bool,
    at: i64,
) -> Result<()> {
    db.with_write("answer check", |c| {
        c.execute(
            "UPDATE answer_stamps SET outcome = ?2, detail = ?3, decoy = ?4, checked_at = ?5,
             asked_at = COALESCE(asked_at, ?5),
             material = CASE WHEN ?2 IN ('fail', 'tampered') THEN material ELSE NULL END
             WHERE rid = ?1",
            params![rid, outcome, detail, decoy as i64, at],
        )?;
        Ok(())
    })
}

/// The stamps of `network_id` received at or after `since` and not asked
/// about yet: what an ask picks from, uniformly.
pub(crate) fn unasked(db: &crate::db::PomDb, network_id: &str, since: i64) -> Result<Vec<String>> {
    db.with_read("answer stamps unasked", |c| {
        let mut stmt = c.prepare(
            "SELECT rid FROM answer_stamps WHERE network_id = ?1 AND created_at >= ?2 AND asked_at IS NULL",
        )?;
        let rows = stmt
            .query_map(params![network_id, since], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(rows)
    })
}

/// Marks a stamp asked at `at`, as a decoy when its material will not be
/// checked.
pub(crate) fn mark_asked(db: &crate::db::PomDb, rid: &str, at: i64, decoy: bool) -> Result<()> {
    db.with_write("answer stamp asked", |c| {
        c.execute(
            "UPDATE answer_stamps SET asked_at = ?2, decoy = ?3 WHERE rid = ?1 AND asked_at IS NULL",
            params![rid, at, decoy as i64],
        )?;
        Ok(())
    })
}

/// The stamps asked about whose material has not come yet.
pub(crate) fn awaiting(db: &crate::db::PomDb) -> Result<Vec<KeptStamp>> {
    db.with_read("answer stamps awaiting", |c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLUMNS} FROM answer_stamps WHERE asked_at IS NOT NULL AND outcome IS NULL"
        ))?;
        let rows = stmt
            .query_map([], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

/// Keeps a stamp's material until its check runs (`outcome` `queued`).
pub(crate) fn queue(db: &crate::db::PomDb, rid: &str, material: &str) -> Result<()> {
    db.with_write("answer check queued", |c| {
        c.execute(
            "UPDATE answer_stamps SET outcome = 'queued', material = ?2 WHERE rid = ?1",
            params![rid, material],
        )?;
        Ok(())
    })
}

/// The oldest queued check and its material.
pub(crate) fn next_queued(db: &crate::db::PomDb) -> Result<Option<(KeptStamp, String)>> {
    db.with_read("answer check next", |c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLUMNS}, material FROM answer_stamps WHERE outcome = 'queued' AND material IS NOT NULL
             ORDER BY asked_at LIMIT 1"
        ))?;
        let mut rows = stmt.query_map([], |r| Ok((row(r)?, r.get::<_, String>(14)?)))?;
        Ok(rows.next().transpose()?)
    })
}

/// The failed answers kept since `since` whose report the principal has not
/// taken yet, each with its material when it came.
pub(crate) fn unreported(
    db: &crate::db::PomDb,
    since: i64,
) -> Result<Vec<(KeptStamp, Option<String>)>> {
    db.with_read("answer reports pending", |c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLUMNS}, material FROM answer_stamps
             WHERE outcome IN ('fail', 'tampered', 'missing') AND reported_at IS NULL AND created_at >= ?1
             ORDER BY checked_at"
        ))?;
        let rows = stmt
            .query_map(params![since], |r| Ok((row(r)?, r.get::<_, Option<String>>(14)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

/// The principal took the report (`note` empty) or refused it (`note` its
/// reason); either way it is not sent again and the material goes.
pub(crate) fn mark_reported(
    db: &crate::db::PomDb,
    rid: &str,
    at: i64,
    note: Option<&str>,
) -> Result<()> {
    db.with_write("answer reported", |c| {
        c.execute(
            "UPDATE answer_stamps SET reported_at = ?2, report_note = ?3, material = NULL WHERE rid = ?1",
            params![rid, at, note],
        )?;
        Ok(())
    })
}

/// How many queued checks wait on this machine.
pub(crate) fn queued_count(db: &crate::db::PomDb) -> Result<i64> {
    db.with_read("answer checks queued", |c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM answer_stamps WHERE outcome = 'queued'",
            [],
            |r| r.get(0),
        )?)
    })
}

/// Drops stamps older than `before`.
pub(crate) fn prune(db: &crate::db::PomDb, before: i64) -> Result<usize> {
    db.with_write("answer stamps prune", |c| {
        Ok(c.execute(
            "DELETE FROM answer_stamps WHERE created_at < ?1",
            params![before],
        )?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token_for(visitor: &str, rid: &str) -> String {
        let key = ed25519_dalek::SigningKey::from_bytes(&[5; 32]);
        let entry_key = hex::encode(key.verifying_key().as_bytes());
        let claims = StampClaims {
            net: "n".into(),
            entry: metering_core::node_id_of_pubkey_hex(&entry_key).unwrap(),
            entry_key,
            visitor: visitor.into(),
            rid: rid.into(),
            t: 1000,
            model: stamp::ModelClaim {
                label: "m".into(),
                identity: "sha256:aa".into(),
            },
            engine: "llama.cpp".into(),
            tokens: "t".into(),
            sampling: "s".into(),
            stages: "p".into(),
            hidden_reasoning: false,
        };
        stamp::sign(&claims, &key).unwrap()
    }

    #[test]
    fn the_stamp_is_read_from_the_answers_tail() {
        let token = token_for("me", "r1");
        let body = format!(r#"data: {{"x_pom":{{"payment":null,"stamp":"{token}"}}}}"#);
        assert_eq!(last_stamp(body.as_bytes()), Some(token));
        assert_eq!(last_stamp(br#"{"x_pom":{"stamp":null}}"#), None);
    }

    #[test]
    fn a_visitor_keeps_its_own_stamps_only() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::PomDb::open(dir.path().join("pom.db")).unwrap();
        assert!(keep(&db, "net", "me", &token_for("me", "r1"), b"hello")
            .unwrap()
            .is_some());
        assert!(keep(&db, "net", "me", &token_for("someone", "r2"), b"x")
            .unwrap()
            .is_none());
        assert!(keep(&db, "net", "me", "not-a-token", b"x").is_err());
        let kept = stamps_of(&db, "net", 0).unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].received, "hello");
        set_outcome(&db, "r1", "pass", "", false, 2000).unwrap();
        let kept = stamp_by_rid(&db, "r1").unwrap().unwrap();
        assert_eq!(kept.outcome.as_deref(), Some("pass"));
        assert_eq!(kept.asked_at, Some(2000));
        assert!(unreported(&db, 0).unwrap().is_empty());
        assert_eq!(prune(&db, 1001).unwrap(), 1);
    }

    #[test]
    fn a_failed_answer_waits_for_its_report_with_its_material() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::PomDb::open(dir.path().join("pom.db")).unwrap();
        keep(&db, "net", "me", &token_for("me", "r1"), b"hello").unwrap();
        keep(&db, "net", "me", &token_for("me", "r2"), b"hello").unwrap();
        queue(&db, "r1", "{\"m\":1}").unwrap();
        queue(&db, "r2", "{\"m\":2}").unwrap();
        set_outcome(&db, "r1", "fail", "{}", false, 2000).unwrap();
        set_outcome(&db, "r2", "pass", "{}", false, 2000).unwrap();
        let pending = unreported(&db, 0).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].0.rid, "r1");
        assert_eq!(pending[0].1.as_deref(), Some("{\"m\":1}"));
        mark_reported(&db, "r1", 2100, None).unwrap();
        assert!(unreported(&db, 0).unwrap().is_empty());
        let kept = stamp_by_rid(&db, "r1").unwrap().unwrap();
        assert_eq!(kept.reported_at, Some(2100));
        assert_eq!(kept.report_note, None);
    }
}
