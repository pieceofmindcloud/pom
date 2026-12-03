//! The onion-sealed route (need-to-know workers spec,
//! `docs/superpowers/specs/2026-12-01-need-to-know-workers-design.md`, 5.2 and
//! decision 1): a hop learns only the hop right after it.
//!
//! The gateway (an admin, the only node that knows the plan) seals one layer
//! per hop, to that hop's node key, innermost first: hop *i* opens its layer
//! and finds the step it forwards to (`next`, `None` at the tail), how many
//! hops come after that one (`remaining`), and the still-sealed layer of hop
//! *i+1* (`inner`), which it hands on as the frame's `route`. Nothing else in
//! the frame names a hop.
//!
//! - **Key:** each hop's X25519 key is derived from its Ed25519 node key (the
//!   birational map), so no new key is published or stored.
//! - **Seal:** an ephemeral X25519 key per layer; the AEAD key is
//!   `SHA-256(label || shared || ephemeral public || hop public)`; the layer is
//!   `ephemeral public (32) || nonce (12) || ChaCha20-Poly1305 ciphertext`,
//!   base64 (standard, padded).
//! - **Cost:** the route is sealed once per plan and travels with every frame
//!   of the request; a hop opens a given blob once and keeps the result by the
//!   blob's SHA-256 (`CACHE_CAP` entries), so later frames cost a hash and a
//!   lookup, never a decryption.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine as _;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::pipeline::PipelineStep;

/// The frame key that carries the sealed route.
pub(crate) const ROUTE_KEY: &str = "route";
/// The frame key that says how many hops are left counting the receiver, for
/// the frame deadline: a count, never an identity.
pub(crate) const HOPS_LEFT_KEY: &str = "hops_left";

const LABEL: &[u8] = b"pom/onion-route/1";
const CACHE_CAP: usize = 4096;

/// What a hop finds in its layer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct RouteLayer {
    /// The step this hop forwards to; `None` at the tail.
    #[serde(default)]
    pub next: Option<PipelineStep>,
    /// Hops after `next`.
    #[serde(default)]
    pub remaining: usize,
    /// `next`'s still-sealed layer.
    #[serde(default)]
    pub inner: Option<String>,
}

static OWN_SECRET: OnceLock<x25519_dalek::StaticSecret> = OnceLock::new();

/// Installs this node's key, once at startup (`main`). A node without it
/// cannot open a route, and refuses frames that carry one.
pub(crate) fn install_node_key(signing_key: &ed25519_dalek::SigningKey) {
    let _ = OWN_SECRET.set(x25519_dalek::StaticSecret::from(signing_key.to_scalar_bytes()));
}

fn hop_public(pubkey_hex: &str) -> Result<x25519_dalek::PublicKey> {
    let bytes: [u8; 32] = hex::decode(pubkey_hex.trim())
        .context("hop key is not hex")?
        .try_into()
        .map_err(|_| anyhow!("hop key is not 32 bytes"))?;
    let verifying = ed25519_dalek::VerifyingKey::from_bytes(&bytes).context("hop key is not Ed25519")?;
    Ok(x25519_dalek::PublicKey::from(verifying.to_montgomery().to_bytes()))
}

fn aead_key(shared: &[u8; 32], ephemeral: &[u8; 32], hop: &[u8; 32]) -> ChaCha20Poly1305 {
    let mut hasher = Sha256::new();
    hasher.update(LABEL);
    hasher.update(shared);
    hasher.update(ephemeral);
    hasher.update(hop);
    let key: [u8; 32] = hasher.finalize().into();
    ChaCha20Poly1305::new(&key.into())
}

fn seal_layer(hop: &x25519_dalek::PublicKey, layer: &RouteLayer) -> Result<String> {
    use rand::RngCore;
    let ephemeral = x25519_dalek::StaticSecret::random_from_rng(rand::rngs::OsRng);
    let ephemeral_public = x25519_dalek::PublicKey::from(&ephemeral);
    let shared = ephemeral.diffie_hellman(hop);
    let cipher = aead_key(shared.as_bytes(), ephemeral_public.as_bytes(), hop.as_bytes());
    let mut nonce = [0u8; 12];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    let plaintext = serde_json::to_vec(layer)?;
    let sealed = cipher
        .encrypt(Nonce::from_slice(&nonce), plaintext.as_slice())
        .map_err(|_| anyhow!("could not seal a route layer"))?;
    let mut out = Vec::with_capacity(32 + 12 + sealed.len());
    out.extend_from_slice(ephemeral_public.as_bytes());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    Ok(base64::engine::general_purpose::STANDARD.encode(out))
}

/// The key the in-process test benches seal to and open with: they run every
/// hop in one process with no node key installed, so in a test build every
/// layer is sealed to it (the unit tests below use `seal_route_strict`).
#[cfg(test)]
fn test_signing_key() -> ed25519_dalek::SigningKey {
    ed25519_dalek::SigningKey::from_bytes(&[42; 32])
}

/// Seals `steps` (the head first) into the head's layer: the value of the
/// head frame's `route`. Every step needs its `pubkey`.
pub(crate) fn seal_route(steps: &[PipelineStep]) -> Result<String> {
    #[cfg(test)]
    {
        let fallback = hex::encode(test_signing_key().verifying_key().to_bytes());
        let steps: Vec<PipelineStep> = steps
            .iter()
            .cloned()
            .map(|mut step| {
                step.pubkey = fallback.clone();
                step
            })
            .collect();
        return seal_route_strict(&steps);
    }
    #[allow(unreachable_code)]
    seal_route_strict(steps)
}

fn seal_route_strict(steps: &[PipelineStep]) -> Result<String> {
    if steps.is_empty() {
        bail!("an empty plan has no route");
    }
    let mut inner: Option<String> = None;
    for (index, step) in steps.iter().enumerate().rev() {
        if step.pubkey.trim().is_empty() {
            bail!("hop {} announces no key to seal its route to", step.node_id);
        }
        let layer = RouteLayer {
            next: steps.get(index + 1).cloned(),
            remaining: steps.len().saturating_sub(index + 2),
            inner: inner.take(),
        };
        inner = Some(seal_layer(&hop_public(&step.pubkey)?, &layer)?);
    }
    Ok(inner.expect("a non-empty plan seals at least one layer"))
}

fn cache() -> &'static Mutex<HashMap<[u8; 32], Arc<RouteLayer>>> {
    static CACHE: OnceLock<Mutex<HashMap<[u8; 32], Arc<RouteLayer>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Opens this node's layer of `blob` with the installed key.
pub(crate) fn open_route(blob: &str) -> Result<Arc<RouteLayer>> {
    #[cfg(test)]
    if OWN_SECRET.get().is_none() {
        return open_route_with(&x25519_dalek::StaticSecret::from(test_signing_key().to_scalar_bytes()), blob);
    }
    let secret = OWN_SECRET.get().ok_or_else(|| anyhow!("this node has no key to open a route"))?;
    open_route_with(secret, blob)
}

fn open_route_with(secret: &x25519_dalek::StaticSecret, blob: &str) -> Result<Arc<RouteLayer>> {
    let digest: [u8; 32] = Sha256::digest(blob.as_bytes()).into();
    if let Some(layer) = cache().lock().expect("onion cache lock").get(&digest) {
        return Ok(layer.clone());
    }
    let layer = open_route_uncached(secret, blob)?;
    let mut cache = cache().lock().expect("onion cache lock");
    if cache.len() >= CACHE_CAP {
        cache.clear();
    }
    cache.insert(digest, layer.clone());
    Ok(layer)
}

/// Opens a layer without the cache: a telemetry entry is opened once.
fn open_route_uncached(secret: &x25519_dalek::StaticSecret, blob: &str) -> Result<Arc<RouteLayer>> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(blob.trim())
        .context("route is not base64")?;
    if bytes.len() < 32 + 12 + 16 {
        bail!("route is too short");
    }
    let ephemeral: [u8; 32] = bytes[..32].try_into().expect("checked length");
    let nonce = &bytes[32..44];
    let own_public = x25519_dalek::PublicKey::from(secret);
    let shared = secret.diffie_hellman(&x25519_dalek::PublicKey::from(ephemeral));
    let cipher = aead_key(shared.as_bytes(), &ephemeral, own_public.as_bytes());
    let plaintext = cipher
        .decrypt(Nonce::from_slice(nonce), &bytes[44..])
        .map_err(|_| anyhow!("route is not sealed to this node"))?;
    Ok(Arc::new(serde_json::from_slice::<RouteLayer>(&plaintext).context("route layer")?))
}

/// What a hop reads from a frame: the step it forwards to (empty at the
/// tail), carrying that step's sealed layer (`PipelineStep::route`). `None`
/// when the frame carries no route (the hub path: the gateway calls each hop
/// itself).
pub(crate) fn hops_of(meta: &serde_json::Value) -> Result<Option<Vec<PipelineStep>>> {
    let Some(blob) = meta.get(ROUTE_KEY).and_then(serde_json::Value::as_str) else {
        return Ok(None);
    };
    let layer = open_route(blob)?;
    Ok(Some(
        layer
            .next
            .clone()
            .map(|mut next| {
                next.route = layer.inner.clone();
                next.route_remaining = layer.remaining;
                next
            })
            .into_iter()
            .collect(),
    ))
}

/// Puts the head's route on a frame from the gateway, with the hop count the
/// frame deadline reads.
pub(crate) fn put_route(meta: &mut serde_json::Value, steps: &[PipelineStep]) -> Result<()> {
    meta[ROUTE_KEY] = serde_json::Value::String(seal_route(steps)?);
    meta[HOPS_LEFT_KEY] = serde_json::json!(steps.len());
    put_telemetry_key(meta);
    Ok(())
}

/// The frame key with the gateway's telemetry key (X25519 public, hex): each
/// hop seals its trace entry to it (`seal_entry`), so the hops after it carry
/// entries they cannot read (spec 5.3, decision 3).
pub(crate) const TELEMETRY_KEY: &str = "telemetry_key";

fn own_secret_for_tests_or_node() -> Option<x25519_dalek::StaticSecret> {
    #[cfg(test)]
    if OWN_SECRET.get().is_none() {
        return Some(x25519_dalek::StaticSecret::from(test_signing_key().to_scalar_bytes()));
    }
    OWN_SECRET.get().cloned()
}

/// This node's telemetry key, as a gateway puts it on its frames.
pub(crate) fn telemetry_key() -> Option<String> {
    own_secret_for_tests_or_node().map(|secret| hex::encode(x25519_dalek::PublicKey::from(&secret).as_bytes()))
}

/// A hop's trace entry sealed to `key_hex`: `{"sealed": blob}`. An unusable
/// key leaves the entry out rather than in the clear.
pub(crate) fn seal_entry(entry: &serde_json::Value, key_hex: &str) -> serde_json::Value {
    let sealed = hex::decode(key_hex.trim())
        .ok()
        .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
        .and_then(|bytes| {
            let key = x25519_dalek::PublicKey::from(bytes);
            let layer = RouteLayer { next: None, remaining: 0, inner: Some(entry.to_string()) };
            seal_layer(&key, &layer).ok()
        });
    match sealed {
        Some(blob) => serde_json::json!({ "sealed": blob }),
        None => serde_json::json!({}),
    }
}

/// Seals `entry` when the frame that reached this hop names a telemetry key.
pub(crate) fn seal_entry_for(inbound_meta: &serde_json::Value, entry: serde_json::Value) -> serde_json::Value {
    match inbound_meta.get(TELEMETRY_KEY).and_then(serde_json::Value::as_str) {
        Some(key) => seal_entry(&entry, key),
        None => entry,
    }
}

/// The gateway's reading of one `hop_timings` entry: itself when in the
/// clear, the opened entry when sealed, every opened part when a remote
/// stream's head kept sealed entries apart (`sealed_parts`).
pub(crate) fn open_entry(entry: &serde_json::Value) -> Vec<serde_json::Value> {
    let open = |blob: &str| -> Option<serde_json::Value> {
        let secret = own_secret_for_tests_or_node()?;
        let layer = open_route_uncached(&secret, blob).ok()?;
        serde_json::from_str(layer.inner.as_deref()?).ok()
    };
    if let Some(blob) = entry.get("sealed").and_then(serde_json::Value::as_str) {
        return open(blob).into_iter().collect();
    }
    if let Some(parts) = entry.get("sealed_parts").and_then(serde_json::Value::as_array) {
        return parts.iter().filter_map(serde_json::Value::as_str).filter_map(open).collect();
    }
    vec![entry.clone()]
}

/// The frame's `pipeline_id`: a digest of the hop chain, so a hop can tell
/// one chain from another without reading who is on it.
pub(crate) fn opaque_pipeline_id(hop_chain: &str) -> String {
    hex::encode(&Sha256::digest(hop_chain.as_bytes())[..12])
}

/// Puts a route already sealed for `hops` hops on a frame (a prefill seals
/// once and sends it with every chunk).
pub(crate) fn put_sealed(meta: &mut serde_json::Value, route: &str, hops: usize) {
    meta[ROUTE_KEY] = serde_json::Value::String(route.to_string());
    meta[HOPS_LEFT_KEY] = serde_json::json!(hops);
    put_telemetry_key(meta);
}

fn put_telemetry_key(meta: &mut serde_json::Value) {
    if let Some(key) = telemetry_key() {
        meta[TELEMETRY_KEY] = serde_json::Value::String(key);
    }
}

/// Copies the gateway's telemetry key onto a frame a hop builds for the next.
pub(crate) fn carry_telemetry_key(request_meta: &serde_json::Value, forward_meta: &mut serde_json::Value) {
    if let Some(key) = request_meta.get(TELEMETRY_KEY) {
        forward_meta[TELEMETRY_KEY] = key.clone();
    }
}

/// Hands the sealed `inner` layer on to the next hop's frame; `hops_after`
/// is how many hops follow the next one.
pub(crate) fn pass_on(meta: &mut serde_json::Value, inner: Option<&str>, hops_after: usize) {
    match inner {
        Some(inner) => meta[ROUTE_KEY] = serde_json::Value::String(inner.to_string()),
        None => {
            if let Some(object) = meta.as_object_mut() {
                object.remove(ROUTE_KEY);
            }
        }
    }
    meta[HOPS_LEFT_KEY] = serde_json::json!(hops_after + 1);
}

/// On the forwarding hop, just before sending to `next`: puts `next`'s
/// sealed layer on the frame and says whether `next` is the tail. A step
/// with no layer (the hub path) leaves the frame alone.
pub(crate) fn advance_to(meta: &mut serde_json::Value, next: &PipelineStep) {
    if let Some(inner) = next.route.as_deref() {
        pass_on(meta, Some(inner), next.route_remaining);
        meta["is_last"] = serde_json::json!(next.route_remaining == 0);
    }
}

/// Hops left on a frame counting its receiver (1 without a route).
pub(crate) fn hops_left(meta: &serde_json::Value) -> usize {
    meta.get(HOPS_LEFT_KEY)
        .and_then(serde_json::Value::as_u64)
        .map(|n| n as usize)
        .unwrap_or(1)
        .max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(seed: u8) -> (ed25519_dalek::SigningKey, PipelineStep) {
        let key = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
        let step = PipelineStep {
            node_id: format!("node-{seed}"),
            inference_url: format!("http://10.0.0.{seed}:8181"),
            inference_candidates: vec![],
            quic_addr_candidates: vec![],
            start_layer: 0,
            end_layer: 0,
            exec_start: 0,
            exec_end: 0,
            inference_frame_capabilities: vec![],
            endpoint_id: None,
            endpoint_addr_candidates: vec![],
            pubkey: hex::encode(key.verifying_key().to_bytes()),
            route: None,
            route_remaining: 0,
        };
        (key, step)
    }

    fn secret(key: &ed25519_dalek::SigningKey) -> x25519_dalek::StaticSecret {
        x25519_dalek::StaticSecret::from(key.to_scalar_bytes())
    }

    /// Each hop opens only its own layer and learns only the hop after it;
    /// the tail learns nobody. A layer sealed to one hop does not open on
    /// another, and the head's blob names no hop in the clear.
    #[test]
    fn each_hop_learns_only_its_successor() {
        let (k0, s0) = node(1);
        let (k1, s1) = node(2);
        let (k2, s2) = node(3);
        let steps = vec![s0, s1.clone(), s2.clone()];
        let head_blob = seal_route_strict(&steps).unwrap();
        assert!(!head_blob.contains("node-"));

        let head = open_route_with(&secret(&k0), &head_blob).unwrap();
        assert_eq!(head.next.as_ref().unwrap().node_id, s1.node_id);
        assert_eq!(head.remaining, 1);
        let middle_blob = head.inner.clone().unwrap();
        assert!(open_route_with(&secret(&k2), &middle_blob).is_err());

        let middle = open_route_with(&secret(&k1), &middle_blob).unwrap();
        assert_eq!(middle.next.as_ref().unwrap().node_id, s2.node_id);
        assert_eq!(middle.remaining, 0);

        let tail = open_route_with(&secret(&k2), middle.inner.as_ref().unwrap()).unwrap();
        assert!(tail.next.is_none());
        assert!(tail.inner.is_none());
    }

    /// A hop without a key cannot be sealed to: the plan is refused, never
    /// sent in the clear.
    #[test]
    fn a_hop_without_a_key_refuses_the_route() {
        let (_, s0) = node(4);
        let (_, mut s1) = node(5);
        s1.pubkey.clear();
        assert!(seal_route_strict(&[s0, s1]).is_err());
    }

    /// The frame helpers: the gateway's frame says how many hops are left,
    /// and passing on the tail's layer leaves no route.
    #[test]
    fn the_frame_carries_a_count_and_the_tail_gets_no_route() {
        let (_, s0) = node(6);
        let (_, s1) = node(7);
        let mut meta = serde_json::json!({});
        put_route(&mut meta, &[s0, s1]).unwrap();
        assert_eq!(hops_left(&meta), 2);
        let mut forward = serde_json::json!({});
        pass_on(&mut forward, None, 0);
        assert!(forward.get(ROUTE_KEY).is_none());
        assert_eq!(hops_left(&forward), 1);
    }

    /// A hop's trace entry sealed to the gateway's telemetry key opens only
    /// there, alone or kept apart as a remote stream's parts; an entry in
    /// the clear passes as it is.
    #[test]
    fn a_sealed_trace_entry_opens_only_at_the_gateway() {
        let key = telemetry_key().unwrap();
        let entry = serde_json::json!({"processing_ms": 7, "node_timings": {"gpu": "x"}});
        let sealed = seal_entry(&entry, &key);
        assert!(sealed.get("sealed").is_some());
        assert!(!sealed.to_string().contains("processing_ms"));
        assert_eq!(open_entry(&sealed), vec![entry.clone()]);
        let parts = serde_json::json!({"sealed_parts": [sealed["sealed"].clone(), sealed["sealed"].clone()]});
        assert_eq!(open_entry(&parts).len(), 2);
        assert_eq!(open_entry(&entry), vec![entry.clone()]);
        // Sealed to someone else, it opens to nothing here.
        let (other, _) = node(9);
        let foreign = hex::encode(x25519_dalek::PublicKey::from(&secret(&other)).as_bytes());
        assert!(open_entry(&seal_entry(&entry, &foreign)).is_empty());
        // A frame with the key seals; one without leaves the entry alone.
        let inbound = serde_json::json!({ TELEMETRY_KEY: key });
        assert!(seal_entry_for(&inbound, entry.clone()).get("sealed").is_some());
        assert_eq!(seal_entry_for(&serde_json::json!({}), entry.clone()), entry);
    }
}
