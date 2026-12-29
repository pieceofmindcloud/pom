//! The stamp an admin entry node signs on every answer it gives a visitor,
//! and the material it keeps for that answer (visitor verification spec, 2-4).
//!
//! The stamp binds the network at answer time: whatever the visitor later
//! asks about the answer must match the digests it carries. The material is
//! kept on this node only (`answer_material` in `pom.db`) and answered to the
//! visitor the stamp names (`super::routes`).

use crate::gateway::GatewayState;
use anyhow::{bail, Result};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Tables of both sides, created by `db.rs`: the material an entry node keeps,
/// and the stamps and checks a visitor keeps.
pub(crate) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS answer_material (
        rid TEXT PRIMARY KEY,
        visitor TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        material TEXT NOT NULL,
        route TEXT NOT NULL DEFAULT '[]'
    );
    CREATE INDEX IF NOT EXISTS answer_material_created_idx ON answer_material(created_at);
    CREATE TABLE IF NOT EXISTS answer_stamps (
        rid TEXT PRIMARY KEY,
        network_id TEXT NOT NULL,
        entry TEXT NOT NULL,
        model TEXT NOT NULL,
        stamp TEXT NOT NULL,
        received TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        asked_at INTEGER,
        outcome TEXT,
        detail TEXT,
        checked_at INTEGER,
        decoy INTEGER NOT NULL DEFAULT 0,
        material TEXT,
        reported_at INTEGER,
        report_note TEXT
    );
    CREATE INDEX IF NOT EXISTS answer_stamps_network_idx ON answer_stamps(network_id, created_at);
    CREATE TABLE IF NOT EXISTS answer_reports (
        rid TEXT PRIMARY KEY,
        network_id TEXT NOT NULL,
        visitor TEXT NOT NULL,
        entry TEXT NOT NULL,
        model TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        reported_at INTEGER NOT NULL,
        outcome TEXT NOT NULL,
        detail TEXT NOT NULL,
        stamp TEXT NOT NULL,
        received TEXT NOT NULL,
        material TEXT,
        rerun_outcome TEXT,
        rerun_detail TEXT,
        rerun_at INTEGER
    );
    CREATE INDEX IF NOT EXISTS answer_reports_network_idx ON answer_reports(network_id, reported_at);
"#;

/// Received text a visitor keeps per stamp, enough for the binding check.
pub(crate) const RECEIVED_CAP: usize = 512 << 10;

pub(crate) fn header() -> String {
    format!(
        r#"{{"alg":"EdDSA","typ":"{}-answer-stamp/v1"}}"#,
        brand::slug()
    )
}

/// The model an answer came from: the deployment's label and the identity
/// of the whole GGUF its slices come from (`sha256:<hex>` or `pom:<id>`),
/// empty when the deployment record proves none.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ModelClaim {
    pub(crate) label: String,
    #[serde(default)]
    pub(crate) identity: String,
}

/// What a stamp says (spec 2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StampClaims {
    /// The network's id (`net`, as receipts name it).
    pub(crate) net: String,
    /// The entry node that signed, and its key (hex).
    pub(crate) entry: String,
    pub(crate) entry_key: String,
    /// The visitor node the answer is for.
    pub(crate) visitor: String,
    pub(crate) rid: String,
    /// Unix seconds, when the generation ended.
    pub(crate) t: i64,
    pub(crate) model: ModelClaim,
    pub(crate) engine: String,
    /// `receipt::tokens_digest(prompt, output)` of the material's sequence.
    pub(crate) tokens: String,
    /// SHA-256 of the material's `sampling` text.
    pub(crate) sampling: String,
    /// SHA-256 of the material's `stages` text.
    pub(crate) stages: String,
    /// The route's output kept the model's reasoning from the visitor, so
    /// the output tokens cannot be matched to what it received (spec 5).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) hidden_reasoning: bool,
}

/// One machine of the pipeline that ran an answer, kept on the entry node
/// beside the material and never handed to the visitor (need to know): what
/// a principal reads when a visitor reports the answer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RouteStep {
    pub(crate) node_id: String,
    pub(crate) start_layer: u32,
    pub(crate) end_layer: u32,
}

pub(crate) fn route_of(plan: &crate::pipeline::PipelinePlan) -> Vec<RouteStep> {
    plan.steps
        .iter()
        .map(|step| RouteStep {
            node_id: step.node_id.clone(),
            start_layer: step.start_layer,
            end_layer: step.end_layer + 1,
        })
        .collect()
}

/// One boundary of the pipeline as it ran: where a stage ended and the
/// formats it received and sent. No node id.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Stage {
    pub(crate) end_layer: u32,
    #[serde(default)]
    pub(crate) wire_in: String,
    #[serde(default)]
    pub(crate) wire_out: String,
}

/// The material of one answer (spec 3, 4).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Material {
    pub(crate) rid: String,
    /// The head's sequence, prompt then output, LE i32 in base64.
    pub(crate) tokens: String,
    pub(crate) prompt_len: u32,
    /// The last stage's sampler, as JSON text (its digest is the stamp's).
    pub(crate) sampling: String,
    /// The pipeline's boundaries, as JSON text (its digest is the stamp's).
    pub(crate) stages: String,
    pub(crate) model: ModelClaim,
    pub(crate) engine: String,
}

pub(crate) fn digest(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

pub(crate) fn encode_tokens(tokens: &[i32]) -> String {
    use base64::Engine;
    let bytes: Vec<u8> = tokens.iter().flat_map(|t| t.to_le_bytes()).collect();
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub(crate) fn sign(claims: &StampClaims, key: &ed25519_dalek::SigningKey) -> Result<String> {
    metering_core::token::sign(&header(), claims, key)
}

/// Opens a stamp signed by the key it names, which must be the entry node's.
pub(crate) fn open(token: &str) -> Result<StampClaims> {
    let claims: StampClaims =
        metering_core::token::open(token, &header(), |c: &StampClaims| c.entry_key.clone())?;
    let node = metering_core::node_id_of_pubkey_hex(&claims.entry_key);
    if node.as_deref() != Some(claims.entry.as_str()) {
        bail!("the stamp's key is not its entry node's");
    }
    Ok(claims)
}

/// Whether `material` is the one `claims` committed to: its three digests,
/// its request and its model.
pub(crate) fn matches(claims: &StampClaims, material: &Material) -> Result<(Vec<i32>, Vec<i32>)> {
    if material.rid != claims.rid {
        bail!("the material is of another answer");
    }
    let tokens = crate::metering_verify::decode_tokens(&material.tokens)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let split = (material.prompt_len as usize).min(tokens.len());
    let (prompt, output) = tokens.split_at(split);
    if metering_core::receipt::tokens_digest(prompt, output) != claims.tokens {
        bail!("the material's tokens are not the ones the stamp named");
    }
    if digest(&material.sampling) != claims.sampling {
        bail!("the material's sampler is not the one the stamp named");
    }
    if digest(&material.stages) != claims.stages {
        bail!("the material's pipeline is not the one the stamp named");
    }
    if material.model != claims.model {
        bail!("the material's model is not the one the stamp named");
    }
    Ok((prompt.to_vec(), output.to_vec()))
}

/// The answer a stamp is asked for: who it is for, on this task.
#[derive(Clone, Debug)]
pub(crate) struct StampAsk {
    pub(crate) visitor: String,
}

tokio::task_local! {
    /// Set by `delegation::delegate_route` for a visitor's request on a
    /// network that stamps; the generation's collector reads it.
    pub(crate) static STAMP: Option<StampAsk>;
}

pub(crate) fn current_ask() -> Option<StampAsk> {
    STAMP.try_with(|ask| ask.clone()).ok().flatten()
}

/// What the gateway collected from the hops' lifecycle answers.
#[derive(Clone, Debug, Default)]
pub(crate) struct Collected {
    pub(crate) tokens: Vec<i32>,
    pub(crate) prompt_len: Option<u32>,
    pub(crate) wires: Vec<Option<metering_core::receipt::WireFormats>>,
    pub(crate) sampling: Option<serde_json::Value>,
}

/// The pipeline's boundaries, from the plan and what each hop reported.
pub(crate) fn stages_of(
    plan: &crate::pipeline::PipelinePlan,
    wires: &[Option<metering_core::receipt::WireFormats>],
) -> Vec<Stage> {
    plan.steps
        .iter()
        .enumerate()
        .map(|(index, step)| {
            let wire = wires.get(index).cloned().flatten().unwrap_or_default();
            Stage {
                end_layer: step.end_layer + 1,
                wire_in: wire.input,
                wire_out: wire.output,
            }
        })
        .collect()
}

/// The model identity of the deployment the plan's head serves, from its
/// deployment record (`DeploymentModel.identity`).
pub(crate) async fn model_of(
    state: &GatewayState,
    plan: &crate::pipeline::PipelinePlan,
    label: &str,
) -> ModelClaim {
    let head = plan.steps.first().map(|step| step.node_id.clone());
    let deploy_id = match head {
        Some(head) => state
            .all_peers()
            .await
            .into_iter()
            .find(|peer| peer.node_id == head)
            .map(|peer| peer.deploy_id)
            .unwrap_or_default(),
        None => String::new(),
    };
    let identity = state
        .database
        .deployment(&deploy_id)
        .ok()
        .flatten()
        .and_then(|record| record.model.identity)
        .map(|identity| match identity {
            crate::deployment::DeploymentIdentity::Sha256 { sha256 } => format!("sha256:{sha256}"),
            crate::deployment::DeploymentIdentity::PomId { pom_id } => format!("pom:{pom_id}"),
        })
        .unwrap_or_default();
    ModelClaim {
        label: label.to_string(),
        identity,
    }
}

/// Signs the stamp of a finished answer and keeps its material. `None` when
/// the head reported no sequence (an older head, or a turn that failed
/// before its release): the answer then carries no stamp.
pub(crate) async fn mint(
    state: &GatewayState,
    ask: &StampAsk,
    plan: &crate::pipeline::PipelinePlan,
    label: &str,
    collected: Collected,
) -> Option<String> {
    if collected.tokens.is_empty() {
        return None;
    }
    let prompt_len = collected
        .prompt_len
        .unwrap_or(collected.tokens.len() as u32)
        .min(collected.tokens.len() as u32);
    let sampling = serde_json::to_string(&collected.sampling.unwrap_or_default()).ok()?;
    let stages = serde_json::to_string(&stages_of(plan, &collected.wires)).ok()?;
    let (prompt, output) = collected.tokens.split_at(prompt_len as usize);
    let model = model_of(state, plan, label).await;
    // The node id is the key's (`identity::NodeId::from_pubkey`), so a
    // visitor can check one against the other.
    let entry_key = hex::encode(state.authority_signing_key.verifying_key().as_bytes());
    let entry = metering_core::node_id_of_pubkey_hex(&entry_key)?;
    let claims = StampClaims {
        net: state.admin_trust.document().net().0.clone(),
        entry,
        entry_key,
        visitor: ask.visitor.clone(),
        rid: uuid::Uuid::new_v4().simple().to_string(),
        t: chrono::Utc::now().timestamp(),
        model: model.clone(),
        engine: "llama.cpp".into(),
        tokens: metering_core::receipt::tokens_digest(prompt, output),
        sampling: digest(&sampling),
        stages: digest(&stages),
        hidden_reasoning: false,
    };
    let material = Material {
        rid: claims.rid.clone(),
        tokens: encode_tokens(&collected.tokens),
        prompt_len,
        sampling,
        stages,
        model,
        engine: claims.engine.clone(),
    };
    let token = sign(&claims, &state.authority_signing_key).ok()?;
    let route = route_of(plan);
    if let Err(error) = store_material(&state.database, &ask.visitor, claims.t, &material, &route) {
        tracing::warn!(
            "attestation: the material of {} was not kept: {error:#}",
            claims.rid
        );
        return None;
    }
    Some(token)
}

pub(crate) fn store_material(
    db: &crate::db::PomDb,
    visitor: &str,
    created_at: i64,
    material: &Material,
    route: &[RouteStep],
) -> Result<()> {
    let text = serde_json::to_string(material)?;
    let route = serde_json::to_string(route)?;
    db.with_write("answer material", |c| {
        c.execute(
            "INSERT OR REPLACE INTO answer_material(rid, visitor, created_at, material, route) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![material.rid, visitor, created_at, text, route],
        )?;
        Ok(())
    })
}

/// The machines that ran `rid`, when this entry node stamped it and still
/// keeps its material.
pub(crate) fn read_route(db: &crate::db::PomDb, rid: &str) -> Result<Option<Vec<RouteStep>>> {
    db.with_read("answer route read", |c| {
        let mut stmt = c.prepare("SELECT route FROM answer_material WHERE rid = ?1")?;
        let mut rows = stmt.query(params![rid])?;
        match rows.next()? {
            Some(row) => {
                let text: String = row.get(0)?;
                Ok(serde_json::from_str(&text).ok())
            }
            None => Ok(None),
        }
    })
}

/// The material of `rid` and the visitor it is for.
pub(crate) fn read_material(
    db: &crate::db::PomDb,
    rid: &str,
) -> Result<Option<(String, Material)>> {
    db.with_read("answer material read", |c| {
        let mut stmt = c.prepare("SELECT visitor, material FROM answer_material WHERE rid = ?1")?;
        let mut rows = stmt.query(params![rid])?;
        match rows.next()? {
            Some(row) => {
                let visitor: String = row.get(0)?;
                let text: String = row.get(1)?;
                Ok(serde_json::from_str(&text).ok().map(|m| (visitor, m)))
            }
            None => Ok(None),
        }
    })
}

/// Drops material older than `before` (unix seconds).
pub(crate) fn prune_material(db: &crate::db::PomDb, before: i64) -> Result<usize> {
    db.with_write("answer material prune", |c| {
        Ok(c.execute(
            "DELETE FROM answer_material WHERE created_at < ?1",
            params![before],
        )?)
    })
}

/// How long material is kept: the metering retention, the same count of
/// 7-day periods while metering is off (spec 3).
pub(crate) fn retention_secs(settings: &metering_core::settings::MeteringSettings) -> i64 {
    let settings = settings.clone().normalized();
    let period = if settings.enabled {
        settings.cycle_secs
    } else {
        7 * 86_400
    };
    (period as i64) * (settings.retain_cycles as i64 + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claims_for(material: &Material, key: &ed25519_dalek::SigningKey) -> StampClaims {
        let tokens = crate::metering_verify::decode_tokens(&material.tokens).unwrap();
        let (prompt, output) = tokens.split_at(material.prompt_len as usize);
        let entry_key = hex::encode(key.verifying_key().as_bytes());
        StampClaims {
            net: "net-1".into(),
            entry: metering_core::node_id_of_pubkey_hex(&entry_key).unwrap(),
            entry_key,
            visitor: "visitor".into(),
            rid: material.rid.clone(),
            t: 1,
            model: material.model.clone(),
            engine: "llama.cpp".into(),
            tokens: metering_core::receipt::tokens_digest(prompt, output),
            sampling: digest(&material.sampling),
            stages: digest(&material.stages),
            hidden_reasoning: false,
        }
    }

    fn material() -> Material {
        Material {
            rid: "r1".into(),
            tokens: encode_tokens(&[1, 2, 3, 4, 5]),
            prompt_len: 3,
            sampling: r#"{"temperature":0.0}"#.into(),
            stages: r#"[{"end_layer":24,"wire_in":"","wire_out":"f16"}]"#.into(),
            model: ModelClaim {
                label: "m".into(),
                identity: "sha256:ab".into(),
            },
            engine: "llama.cpp".into(),
        }
    }

    #[test]
    fn a_stamp_opens_only_with_its_entry_nodes_key_and_header() {
        let key = ed25519_dalek::SigningKey::from_bytes(&[3; 32]);
        let claims = claims_for(&material(), &key);
        let token = sign(&claims, &key).unwrap();
        assert_eq!(open(&token).unwrap(), claims);
        // A receipt's header is not a stamp's.
        let other = metering_core::token::sign("x", &claims, &key).unwrap();
        assert!(open(&other).is_err());
        // A stamp naming an entry node that is not its signer.
        let mut lying = claims.clone();
        lying.entry = "someone-else".into();
        assert!(open(&sign(&lying, &key).unwrap()).is_err());
    }

    #[test]
    fn the_material_must_be_what_the_stamp_named() {
        let key = ed25519_dalek::SigningKey::from_bytes(&[3; 32]);
        let honest = material();
        let claims = claims_for(&honest, &key);
        let (prompt, output) = matches(&claims, &honest).unwrap();
        assert_eq!(prompt, vec![1, 2, 3]);
        assert_eq!(output, vec![4, 5]);
        let mut other_tokens = honest.clone();
        other_tokens.tokens = encode_tokens(&[1, 2, 3, 4, 6]);
        assert!(matches(&claims, &other_tokens).is_err());
        let mut other_split = honest.clone();
        other_split.prompt_len = 4;
        assert!(matches(&claims, &other_split).is_err());
        let mut other_sampler = honest.clone();
        other_sampler.sampling = r#"{"temperature":0.7}"#.into();
        assert!(matches(&claims, &other_sampler).is_err());
        let mut other_model = honest.clone();
        other_model.model.identity = "sha256:cd".into();
        assert!(matches(&claims, &other_model).is_err());
    }

    #[test]
    fn material_is_kept_and_pruned_by_age() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::PomDb::open(dir.path().join("pom.db")).unwrap();
        store_material(&db, "visitor", 100, &material(), &[]).unwrap();
        let (visitor, read) = read_material(&db, "r1").unwrap().unwrap();
        assert_eq!(visitor, "visitor");
        assert_eq!(read, material());
        assert_eq!(prune_material(&db, 50).unwrap(), 0);
        assert_eq!(prune_material(&db, 101).unwrap(), 1);
        assert!(read_material(&db, "r1").unwrap().is_none());
    }
}
