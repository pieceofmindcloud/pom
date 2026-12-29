//! A visitor's report of a failed check, and the principal's side of it
//! (visitor verification spec, 6): the visitor sends the stamp, the text it
//! received and the material to the network's principal, which keeps the
//! report, rings its bell and, when its operator asks, runs the same check
//! on its own machine. Nothing is refunded and nobody is removed by itself:
//! a confirmed report names the machines that ran the answer, and banning
//! one stays the operator's act.

use super::stamp::{self, Material, RouteStep};
use super::visitor::{KeptStamp, REPORTED_OUTCOMES};
use crate::gateway::GatewayState;
use anyhow::Result;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use rusqlite::params;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::Mutex;

pub(crate) const REPORT_PATH: &str = "/v1/gateway/answer-report";
/// A report's body: the received text and the material, with room to spare.
pub(crate) const REPORT_BODY_LIMIT: usize = 4 << 20;
/// The visitor's detail kept with a report, at most.
const DETAIL_CAP: usize = 16 << 10;
/// How long a principal keeps reports.
const REPORT_KEEP_SECS: i64 = super::STAMP_KEEP_SECS;

static RUNNING: Mutex<Option<HashSet<String>>> = Mutex::new(None);

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// What a visitor sends for a failed answer.
pub(crate) fn report_body(kept: &KeptStamp, material: Option<&str>) -> Value {
    json!({
        "stamp": kept.stamp,
        "outcome": kept.outcome,
        "detail": kept
            .detail
            .as_deref()
            .and_then(|d| serde_json::from_str::<Value>(d).ok())
            .unwrap_or(Value::Null),
        "received": kept.received,
        "material": material
            .and_then(|m| serde_json::from_str::<Value>(m).ok())
            .unwrap_or(Value::Null),
    })
}

#[derive(Debug, Deserialize)]
pub(crate) struct ReportIn {
    pub(crate) stamp: String,
    pub(crate) outcome: String,
    #[serde(default)]
    pub(crate) detail: Value,
    #[serde(default)]
    pub(crate) received: String,
    #[serde(default)]
    pub(crate) material: Option<Material>,
}

type Refusal = (StatusCode, &'static str, &'static str);

fn refuse((status, reason, message): Refusal) -> Response {
    (status, Json(json!({ "error": message, "reason": reason }))).into_response()
}

/// Keeps `report` from `caller` when it is one: a stamp an admin of this
/// network signed for that caller, of an outcome a report is for. The
/// material is kept only when it is the one the stamp names. `Ok(true)` for
/// a report not seen before.
pub(crate) fn accept(
    db: &crate::db::PomDb,
    document: &crate::network_authority::AuthorityDocument,
    caller: &str,
    report: ReportIn,
    at: i64,
) -> Result<Option<stamp::StampClaims>, Refusal> {
    if !REPORTED_OUTCOMES.contains(&report.outcome.as_str()) {
        return Err((
            StatusCode::BAD_REQUEST,
            "unknown_outcome",
            "only a failed, tampered or missing answer is reported",
        ));
    }
    let claims = stamp::open(&report.stamp).map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            "bad_stamp",
            "the stamp does not open",
        )
    })?;
    if claims.visitor != caller {
        return Err((
            StatusCode::FORBIDDEN,
            "not_your_answer",
            "the stamp names another machine",
        ));
    }
    if claims.net != document.net().0 {
        return Err((
            StatusCode::NOT_FOUND,
            "other_network",
            "the stamp is of another network",
        ));
    }
    if !crate::network_authority::is_admin_key(document, &claims.entry, &claims.entry_key) {
        return Err((
            StatusCode::FORBIDDEN,
            "not_an_admin_stamp",
            "no admin of this network signed that stamp",
        ));
    }
    let material = report
        .material
        .filter(|material| stamp::matches(&claims, material).is_ok())
        .and_then(|material| serde_json::to_string(&material).ok());
    let mut detail = report.detail.to_string();
    if detail.len() > DETAIL_CAP {
        detail = json!({ "truncated": true }).to_string();
    }
    let received = report.received.as_bytes();
    let received =
        String::from_utf8_lossy(&received[..received.len().min(stamp::RECEIVED_CAP)]).into_owned();
    let inserted = db
        .with_write("answer report", |c| {
            Ok(c.execute(
                "INSERT OR IGNORE INTO answer_reports(rid, network_id, visitor, entry, model, created_at,
                 reported_at, outcome, detail, stamp, received, material)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    claims.rid,
                    claims.net,
                    caller,
                    claims.entry,
                    claims.model.label,
                    claims.t,
                    at,
                    report.outcome,
                    detail,
                    report.stamp,
                    received,
                    material
                ],
            )?)
        })
        .map_err(|_| {
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "store_unavailable",
                "the principal could not keep the report",
            )
        })?;
    Ok((inserted > 0).then_some(claims))
}

/// `POST /v1/gateway/answer-report` - a visitor's report, signed, to the
/// network's principal.
pub(crate) async fn report_route(
    auth: crate::auth::InternalNodeAuth,
    State(state): State<GatewayState>,
    Json(report): Json<ReportIn>,
) -> Response {
    let Some(caller) = auth.principal() else {
        return refuse((
            StatusCode::FORBIDDEN,
            "signed_call_required",
            "a signed peer call is required",
        ));
    };
    if !crate::webui::is_principal(&state) {
        return refuse((
            StatusCode::FORBIDDEN,
            "not_the_principal",
            "reports go to the network's principal",
        ));
    }
    let outcome = report.outcome.clone();
    let document = state.admin_trust.document();
    match accept(&state.database, &document, &caller.node_id, report, now()) {
        Ok(Some(claims)) => {
            crate::network_journal::note(
                &state,
                crate::network_journal::Level::Error,
                "answer_reported",
                &format!(
                    "A visitor reported an answer of {} that failed its check",
                    claims.model.label
                ),
                json!({
                    "rid": claims.rid,
                    "model": claims.model.label,
                    "visitor": caller.node_id,
                    "outcome": outcome,
                }),
            );
            Json(json!({ "kept": true })).into_response()
        }
        Ok(None) => Json(json!({ "kept": false })).into_response(),
        Err(refusal) => refuse(refusal),
    }
}

/// One report as the principal keeps it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct KeptReport {
    pub(crate) rid: String,
    pub(crate) visitor: String,
    pub(crate) entry: String,
    pub(crate) model: String,
    pub(crate) created_at: i64,
    pub(crate) reported_at: i64,
    pub(crate) outcome: String,
    pub(crate) detail: String,
    pub(crate) stamp: String,
    pub(crate) received: String,
    pub(crate) material: Option<String>,
    pub(crate) rerun_outcome: Option<String>,
    pub(crate) rerun_detail: Option<String>,
    pub(crate) rerun_at: Option<i64>,
}

const COLUMNS: &str = "rid, visitor, entry, model, created_at, reported_at, outcome, detail, stamp, received, material, rerun_outcome, rerun_detail, rerun_at";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<KeptReport> {
    Ok(KeptReport {
        rid: r.get(0)?,
        visitor: r.get(1)?,
        entry: r.get(2)?,
        model: r.get(3)?,
        created_at: r.get(4)?,
        reported_at: r.get(5)?,
        outcome: r.get(6)?,
        detail: r.get(7)?,
        stamp: r.get(8)?,
        received: r.get(9)?,
        material: r.get(10)?,
        rerun_outcome: r.get(11)?,
        rerun_detail: r.get(12)?,
        rerun_at: r.get(13)?,
    })
}

/// The reports of `network_id` taken at or after `since`, newest first.
pub(crate) fn reports_of(
    db: &crate::db::PomDb,
    network_id: &str,
    since: i64,
) -> Result<Vec<KeptReport>> {
    db.with_read("answer reports", |c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLUMNS} FROM answer_reports WHERE network_id = ?1 AND reported_at >= ?2
             ORDER BY reported_at DESC LIMIT 200"
        ))?;
        let rows = stmt
            .query_map(params![network_id, since], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

pub(crate) fn report_by_rid(db: &crate::db::PomDb, rid: &str) -> Result<Option<KeptReport>> {
    db.with_read("answer report", |c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLUMNS} FROM answer_reports WHERE rid = ?1"
        ))?;
        let mut rows = stmt.query_map(params![rid], row)?;
        Ok(rows.next().transpose()?)
    })
}

pub(crate) fn set_rerun(
    db: &crate::db::PomDb,
    rid: &str,
    outcome: &str,
    detail: &str,
    at: i64,
) -> Result<()> {
    db.with_write("answer report rerun", |c| {
        c.execute(
            "UPDATE answer_reports SET rerun_outcome = ?2, rerun_detail = ?3, rerun_at = ?4 WHERE rid = ?1",
            params![rid, outcome, detail, at],
        )?;
        Ok(())
    })
}

pub(crate) fn prune(db: &crate::db::PomDb, before: i64) -> Result<usize> {
    db.with_write("answer reports prune", |c| {
        Ok(c.execute(
            "DELETE FROM answer_reports WHERE reported_at < ?1",
            params![before],
        )?)
    })
}

/// What the principal's own run says about a report: the visitor's failure
/// seen here too, not seen, or not checkable here.
pub(crate) fn rerun_outcome(outcome: &str) -> &'static str {
    match outcome {
        "fail" | "tampered" => "confirmed",
        "pass" => "not_confirmed",
        _ => "cannot",
    }
}

fn running() -> HashSet<String> {
    RUNNING
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
        .unwrap_or_default()
}

fn set_running(rid: &str, on: bool) {
    if let Ok(mut guard) = RUNNING.lock() {
        let set = guard.get_or_insert_with(HashSet::new);
        if on {
            set.insert(rid.to_string());
        } else {
            set.remove(rid);
        }
    }
}

fn route_view(route: Option<Vec<RouteStep>>) -> Value {
    match route {
        Some(route) => Value::Array(
            route
                .into_iter()
                .map(|step| {
                    json!({
                        "node_id": step.node_id,
                        "name": crate::node_names::name_of(&step.node_id),
                        "start_layer": step.start_layer,
                        "end_layer": step.end_layer,
                    })
                })
                .collect(),
        ),
        None => Value::Null,
    }
}

fn not_principal() -> Response {
    refuse((
        StatusCode::FORBIDDEN,
        "not_the_principal",
        "only the network's principal keeps reports",
    ))
}

/// `GET /api/ui/answer-reports` - the reports this principal took, newest
/// first, each with the machines that ran the answer when this node stamped
/// it (`route`, null otherwise) and its own run of the check.
pub(crate) async fn list(
    _auth: crate::auth::ConnectionAuth,
    State(state): State<GatewayState>,
) -> Response {
    if !crate::webui::is_principal(&state) {
        return Json(json!({ "principal": false, "attestations": false, "reports": [] }))
            .into_response();
    }
    let net = state.admin_trust.document().net().0;
    let running = running();
    let reports: Vec<Value> = reports_of(&state.database, &net, now() - REPORT_KEEP_SECS)
        .unwrap_or_default()
        .into_iter()
        .map(|report| {
            let route = stamp::read_route(&state.database, &report.rid)
                .ok()
                .flatten();
            let has_material = report.material.is_some()
                || stamp::read_material(&state.database, &report.rid)
                    .ok()
                    .flatten()
                    .is_some();
            json!({
                "rid": report.rid,
                "visitor": report.visitor,
                "visitor_name": crate::node_names::name_of(&report.visitor),
                "entry": report.entry,
                "entry_name": crate::node_names::name_of(&report.entry),
                "model": report.model,
                "created_at": report.created_at,
                "reported_at": report.reported_at,
                "outcome": report.outcome,
                "detail": serde_json::from_str::<Value>(&report.detail).unwrap_or(Value::Null),
                "can_rerun": has_material,
                "running": running.contains(&report.rid),
                "route": route_view(route),
                "rerun": report.rerun_outcome.as_ref().map(|outcome| json!({
                    "outcome": outcome,
                    "detail": report
                        .rerun_detail
                        .as_deref()
                        .and_then(|d| serde_json::from_str::<Value>(d).ok()),
                    "at": report.rerun_at,
                })),
            })
        })
        .collect();
    Json(json!({
        "principal": true,
        "attestations": super::stamps_on(None),
        "reports": reports,
    }))
    .into_response()
}

/// `POST /api/ui/answer-reports/:rid/rerun` - runs the reported check on
/// this machine, in the background (`202`); the list shows it running, then
/// its outcome.
pub(crate) async fn rerun(
    _auth: crate::auth::ConnectionAuth,
    State(state): State<GatewayState>,
    Path(rid): Path<String>,
) -> Response {
    if !crate::webui::is_principal(&state) {
        return not_principal();
    }
    let Ok(Some(report)) = report_by_rid(&state.database, rid.trim()) else {
        return refuse((
            StatusCode::NOT_FOUND,
            "unknown_report",
            "no report by that id",
        ));
    };
    let material = report
        .material
        .as_deref()
        .and_then(|m| serde_json::from_str::<Material>(m).ok())
        .or_else(|| {
            stamp::read_material(&state.database, &report.rid)
                .ok()
                .flatten()
                .map(|(_, material)| material)
        });
    let Some(material) = material else {
        return refuse((
            StatusCode::CONFLICT,
            "no_material",
            "neither the report nor this machine holds the answer's material",
        ));
    };
    if !super::visitor_job::begin_check() {
        return refuse((
            StatusCode::CONFLICT,
            "check_running",
            "this machine is running another check",
        ));
    }
    set_running(&report.rid, true);
    tokio::spawn(async move {
        let (outcome, detail) =
            super::visitor_job::verify(&state, &report.stamp, &report.received, &material).await;
        let detail = json!({ "outcome": outcome, "detail": detail }).to_string();
        if let Err(error) = set_rerun(
            &state.database,
            &report.rid,
            rerun_outcome(outcome),
            &detail,
            now(),
        ) {
            tracing::warn!(
                "attestation: the re-run of report {} was not kept: {error:#}",
                report.rid
            );
        }
        set_running(&report.rid, false);
        super::visitor_job::end_check();
    });
    (StatusCode::ACCEPTED, Json(json!({ "started": true }))).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(
        principal: &ed25519_dalek::SigningKey,
    ) -> crate::network_authority::AuthorityDocument {
        crate::network_authority::AuthorityDocument::new(
            crate::network_authority::NetworkKey::of_signing_key(principal),
        )
    }

    fn claims_for(
        key: &ed25519_dalek::SigningKey,
        net: &str,
        visitor: &str,
        material: &Material,
    ) -> String {
        let entry_key = hex::encode(key.verifying_key().as_bytes());
        let tokens = crate::metering_verify::decode_tokens(&material.tokens).unwrap();
        let (prompt, output) = tokens.split_at(material.prompt_len as usize);
        let claims = stamp::StampClaims {
            net: net.into(),
            entry: metering_core::node_id_of_pubkey_hex(&entry_key).unwrap(),
            entry_key,
            visitor: visitor.into(),
            rid: material.rid.clone(),
            t: 100,
            model: material.model.clone(),
            engine: "llama.cpp".into(),
            tokens: metering_core::receipt::tokens_digest(prompt, output),
            sampling: stamp::digest(&material.sampling),
            stages: stamp::digest(&material.stages),
            hidden_reasoning: false,
        };
        stamp::sign(&claims, key).unwrap()
    }

    fn material(rid: &str) -> Material {
        Material {
            rid: rid.into(),
            tokens: stamp::encode_tokens(&[1, 2, 3]),
            prompt_len: 1,
            sampling: "{}".into(),
            stages: "[]".into(),
            model: stamp::ModelClaim {
                label: "m".into(),
                identity: "sha256:aa".into(),
            },
            engine: "llama.cpp".into(),
        }
    }

    fn report(token: String, material: Option<Material>) -> ReportIn {
        ReportIn {
            stamp: token,
            outcome: "fail".into(),
            detail: json!({ "verdict": "x" }),
            received: "hello".into(),
            material,
        }
    }

    #[test]
    fn a_report_is_kept_once_for_a_stamp_an_admin_signed_for_the_caller() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::PomDb::open(dir.path().join("pom.db")).unwrap();
        let principal = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let document = document(&principal);
        let net = document.net().0;
        let token = claims_for(&principal, &net, "visitor-a", &material("r1"));
        let kept = accept(
            &db,
            &document,
            "visitor-a",
            report(token.clone(), Some(material("r1"))),
            200,
        )
        .unwrap();
        assert_eq!(kept.unwrap().rid, "r1");
        // The same answer again is not a second report.
        assert!(accept(
            &db,
            &document,
            "visitor-a",
            report(token.clone(), None),
            300
        )
        .unwrap()
        .is_none());
        let reports = reports_of(&db, &net, 0).unwrap();
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].visitor, "visitor-a");
        assert!(reports[0].material.is_some());
        // Another machine cannot report this visitor's answer.
        assert_eq!(
            accept(&db, &document, "visitor-b", report(token, None), 200)
                .unwrap_err()
                .1,
            "not_your_answer"
        );
    }

    #[test]
    fn a_report_is_refused_for_a_stamp_no_admin_signed_or_of_another_network() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::PomDb::open(dir.path().join("pom.db")).unwrap();
        let principal = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let document = document(&principal);
        let net = document.net().0;
        // A visitor signing a stamp with its own key.
        let stranger = ed25519_dalek::SigningKey::from_bytes(&[9; 32]);
        let forged = claims_for(&stranger, &net, "visitor-a", &material("r1"));
        assert_eq!(
            accept(&db, &document, "visitor-a", report(forged, None), 200)
                .unwrap_err()
                .1,
            "not_an_admin_stamp"
        );
        let elsewhere = claims_for(&principal, "other", "visitor-a", &material("r2"));
        assert_eq!(
            accept(&db, &document, "visitor-a", report(elsewhere, None), 200)
                .unwrap_err()
                .1,
            "other_network"
        );
        let token = claims_for(&principal, &net, "visitor-a", &material("r3"));
        let mut passed = report(token, None);
        passed.outcome = "pass".into();
        assert_eq!(
            accept(&db, &document, "visitor-a", passed, 200)
                .unwrap_err()
                .1,
            "unknown_outcome"
        );
    }

    #[test]
    fn material_that_is_not_the_stamped_one_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::PomDb::open(dir.path().join("pom.db")).unwrap();
        let principal = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let document = document(&principal);
        let net = document.net().0;
        let token = claims_for(&principal, &net, "visitor-a", &material("r1"));
        let mut other = material("r1");
        other.tokens = stamp::encode_tokens(&[1, 9, 9]);
        accept(&db, &document, "visitor-a", report(token, Some(other)), 200).unwrap();
        let kept = report_by_rid(&db, "r1").unwrap().unwrap();
        assert_eq!(kept.material, None);
        set_rerun(&db, "r1", "confirmed", "{}", 300).unwrap();
        let kept = report_by_rid(&db, "r1").unwrap().unwrap();
        assert_eq!(kept.rerun_outcome.as_deref(), Some("confirmed"));
        assert_eq!(prune(&db, 201).unwrap(), 1);
    }

    #[test]
    fn the_principals_run_reads_as_confirmed_or_not() {
        assert_eq!(rerun_outcome("fail"), "confirmed");
        assert_eq!(rerun_outcome("tampered"), "confirmed");
        assert_eq!(rerun_outcome("pass"), "not_confirmed");
        assert_eq!(rerun_outcome("cannot"), "cannot");
    }
}
