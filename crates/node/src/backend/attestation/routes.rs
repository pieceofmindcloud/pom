//! `POST /v1/gateway/attestation`: the stamping entry node hands a stamp's
//! material to the visitor the stamp names (visitor verification spec, 3).
//! A signed peer call; the visitor may ask at any time within the retention.

use super::stamp;
use crate::gateway::GatewayState;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::json;

pub(crate) const ATTESTATION_PATH: &str = "/v1/gateway/attestation";

#[derive(Debug, Deserialize)]
pub(crate) struct AttestationAsk {
    pub(crate) rid: String,
}

fn refuse(status: StatusCode, reason: &str, message: &str) -> Response {
    (status, Json(json!({ "error": message, "reason": reason }))).into_response()
}

pub(crate) async fn attestation_route(
    auth: crate::auth::InternalNodeAuth,
    State(state): State<GatewayState>,
    Json(ask): Json<AttestationAsk>,
) -> Response {
    let Some(principal) = auth.principal() else {
        return refuse(
            StatusCode::FORBIDDEN,
            "signed_call_required",
            "a signed peer call is required",
        );
    };
    match answer(&state.database, &principal.node_id, &ask.rid) {
        Ok(material) => Json(json!({ "material": material })).into_response(),
        Err((status, reason, message)) => refuse(status, reason, message),
    }
}

/// The material of `rid` for `caller`, or the refusal.
pub(crate) fn answer(
    db: &crate::db::PomDb,
    caller: &str,
    rid: &str,
) -> Result<stamp::Material, (StatusCode, &'static str, &'static str)> {
    match stamp::read_material(db, rid) {
        Ok(Some((visitor, material))) if visitor == caller => Ok(material),
        // Another visitor's answer is not this caller's to read, and saying
        // it exists would tell it about someone else's requests.
        Ok(_) => Err((
            StatusCode::NOT_FOUND,
            "unknown_answer",
            "this entry node keeps no answer by that id for this machine",
        )),
        Err(_) => Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "store_unavailable",
            "the entry node could not read its answers",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_material_goes_to_the_visitor_it_is_for_only() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::PomDb::open(dir.path().join("pom.db")).unwrap();
        let material = stamp::Material {
            rid: "r1".into(),
            tokens: stamp::encode_tokens(&[1, 2]),
            prompt_len: 1,
            sampling: "{}".into(),
            stages: "[]".into(),
            model: stamp::ModelClaim::default(),
            engine: "llama.cpp".into(),
        };
        stamp::store_material(&db, "visitor-a", 1, &material, &[]).unwrap();
        assert_eq!(answer(&db, "visitor-a", "r1").unwrap(), material);
        assert_eq!(
            answer(&db, "visitor-b", "r1").unwrap_err().1,
            "unknown_answer"
        );
        assert_eq!(
            answer(&db, "visitor-a", "r2").unwrap_err().1,
            "unknown_answer"
        );
    }
}
