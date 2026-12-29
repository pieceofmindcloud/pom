//! Visitors verify their own answers
//! (`docs/superpowers/specs/2026-12-28-visitor-verification-design.md`).
//!
//! An admin entry node of a network that turned
//! `metering.visitor_attestations` on stamps every answer it gives a visitor:
//! a small token it signs, binding the network at answer time to the model,
//! the token sequence, the sampling and the pipeline. It keeps the material
//! (the token ids, the sampler, the boundaries) for the retention, and hands
//! it to the visitor that asks for it later, at random. The visitor re-runs
//! the answer on its own copy of the model and checks every output token.
//!
//! - this file: which networks stamp (`stamps_on`), kept current by the
//!   metering refresher, and read by the inference server's meters;
//! - `stamp.rs`: the stamp, the material and their storage;
//! - `check.rs`: the token test over the visitor's re-run;
//! - `rerun.rs`: the re-run of a stamped sequence through the local model;
//! - `routes.rs`: the route that hands the material to its visitor;
//! - `visitor.rs`: the stamps a visitor keeps and their outcomes;
//! - `visitor_job.rs`: the visitor's asks, checks and verification view.

pub(crate) mod check;
pub(crate) mod reports;
pub(crate) mod rerun;
pub(crate) mod routes;
pub(crate) mod stamp;
pub(crate) mod visitor;
pub(crate) mod visitor_job;

/// A visitor's asks for material per network and day when its operator set
/// none (spec 3): every visitor asks, so the ones that check hide among them.
pub(crate) const DEFAULT_ASKS_PER_DAY: u32 = 12;
/// The most asks per network and day an operator may set.
pub(crate) const MAX_ASKS_PER_DAY: u32 = 1440;

use crate::memberships::NetworkId;
use std::collections::HashSet;
use std::sync::RwLock;

/// The networks this node takes part in that stamp answers; `None` is the
/// own network.
static STAMPING: RwLock<Option<HashSet<Option<NetworkId>>>> = RwLock::new(None);

/// Whether `network` (`None`: the own one) stamps its answers.
pub(crate) fn stamps_on(network: Option<&NetworkId>) -> bool {
    STAMPING
        .read()
        .ok()
        .and_then(|set| set.as_ref().map(|set| set.contains(&network.cloned())))
        .unwrap_or(false)
}

/// Replaces the set of networks that stamp.
pub(crate) fn set_stamping(networks: HashSet<Option<NetworkId>>) {
    if let Ok(mut slot) = STAMPING.write() {
        *slot = Some(networks);
    }
}

/// Reads which networks stamp from the own settings and every remote
/// membership's, as `crate::metering::refresh` reads their metering.
pub(crate) async fn refresh(state: &crate::gateway::GatewayState) {
    let mut networks = HashSet::new();
    let own = {
        let configured = state.auth.read().await.network.clone();
        state
            .database
            .network_settings()
            .ok()
            .flatten()
            .unwrap_or(configured)
    };
    if own.metering.visitor_attestations {
        networks.insert(None);
    }
    if let Some(registry) = crate::registry::get() {
        for id in registry.remote_ids() {
            let Some(context) = registry.get(&id) else {
                continue;
            };
            let Some((auth, _)) = context.admission_parts() else {
                continue;
            };
            if auth.read().await.network.metering.visitor_attestations {
                networks.insert(Some(id));
            }
        }
    }
    set_stamping(networks);
    prune(state, &own.metering);
}

/// How long a visitor keeps the stamps it received: long enough to ask for
/// any of them within a network's retention (two weekly cycles by default).
pub(crate) const STAMP_KEEP_SECS: i64 = 30 * 86_400;

/// Drops material past the own network's retention and stamps past
/// `STAMP_KEEP_SECS`, at most once an hour.
fn prune(
    state: &crate::gateway::GatewayState,
    settings: &metering_core::settings::MeteringSettings,
) {
    use std::sync::atomic::{AtomicI64, Ordering};
    static LAST: AtomicI64 = AtomicI64::new(0);
    let now = chrono::Utc::now().timestamp();
    if now - LAST.load(Ordering::Relaxed) < 3_600 {
        return;
    }
    LAST.store(now, Ordering::Relaxed);
    let material = now - stamp::retention_secs(settings);
    if let Err(error) = stamp::prune_material(&state.database, material) {
        tracing::warn!("attestation: pruning old material failed: {error:#}");
    }
    if let Err(error) = visitor::prune(&state.database, now - STAMP_KEEP_SECS) {
        tracing::warn!("attestation: pruning old stamps failed: {error:#}");
    }
    if let Err(error) = reports::prune(&state.database, now - STAMP_KEEP_SECS) {
        tracing::warn!("attestation: pruning old reports failed: {error:#}");
    }
}

/// Runs `f` with the own network stamping answers, then turns it off. Shares
/// the metering tests' lock: both are process-global.
#[cfg(test)]
pub(crate) fn with_test_stamps<T>(f: impl FnOnce() -> T) -> T {
    let _guard = crate::metering::test_guard();
    set_stamping(HashSet::from([None]));
    let out = f();
    set_stamping(HashSet::new());
    out
}
