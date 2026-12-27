//! The last name each machine announced, kept after it leaves.
//!
//! The screens name a machine by what it announces (`PeerInfo.hostname`:
//! its `node_name`, else its system hostname). A machine out of sight
//! announces nothing, and a screen that names it then (a deployment record,
//! a blocked node, a message in the network Chat) had only its id to show.
//! This book keeps, per `node_id`, the last name seen from it in any network
//! this node is in, saved in `pom.db` (`local_settings` `node_names`) so it
//! survives a restart. `spawn_node_names` refreshes it every
//! `REFRESH_SECS` from the own network's and every membership's live peers;
//! `name_of` fills a gap in an answer and `GET /api/ui/node-names` hands the
//! whole book to the panel. A name is never authority: it is only what the
//! machine said about itself.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tracing::debug;

use crate::gateway::GatewayState;

/// The `local_settings` key of the saved book.
const BOOK_KEY: &str = "node_names";
/// How often the live peers are read into the book.
const REFRESH_SECS: u64 = 30;
/// The most names kept; the ones seen longest ago go first.
const BOOK_CAP: usize = 2000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Entry {
    name: String,
    /// Unix seconds of the last time this name was seen.
    seen: i64,
}

fn book() -> &'static Mutex<HashMap<String, Entry>> {
    static BOOK: OnceLock<Mutex<HashMap<String, Entry>>> = OnceLock::new();
    BOOK.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Set when a name changed since the last save.
static DIRTY: AtomicBool = AtomicBool::new(false);

fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Records `name` as what `node_id` calls itself now. An empty name or id
/// records nothing.
pub(crate) fn note(node_id: &str, name: &str) {
    let name = name.trim();
    if node_id.is_empty() || name.is_empty() {
        return;
    }
    let now = now_secs();
    let mut book = book().lock().expect("node names lock");
    match book.get_mut(node_id) {
        Some(entry) if entry.name == name => {
            // A refresh of the time alone is saved with the next change.
            entry.seen = now;
        }
        _ => {
            book.insert(node_id.to_string(), Entry { name: name.to_string(), seen: now });
            DIRTY.store(true, Ordering::Relaxed);
            if book.len() > BOOK_CAP {
                let mut by_age: Vec<(String, i64)> = book.iter().map(|(id, e)| (id.clone(), e.seen)).collect();
                by_age.sort_by_key(|(_, seen)| *seen);
                for (id, _) in by_age.into_iter().take(book.len() - BOOK_CAP) {
                    book.remove(&id);
                }
            }
        }
    }
}

/// The last name `node_id` announced, if this node ever saw one.
pub(crate) fn name_of(node_id: &str) -> Option<String> {
    book().lock().expect("node names lock").get(node_id).map(|e| e.name.clone())
}

/// Every name in the book, by `node_id`.
pub(crate) fn all() -> HashMap<String, String> {
    book().lock().expect("node names lock").iter().map(|(id, e)| (id.clone(), e.name.clone())).collect()
}

/// Takes the saved book back, keeping a name noted since the start.
fn restore(state: &GatewayState) {
    let saved: HashMap<String, Entry> = state
        .database
        .local_setting_json(BOOK_KEY)
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let mut book = book().lock().expect("node names lock");
    for (id, entry) in saved {
        match book.get(&id) {
            Some(held) if held.seen >= entry.seen => {}
            _ => {
                book.insert(id, entry);
            }
        }
    }
}

/// Saves the book when a name changed since the last save.
fn save(state: &GatewayState) {
    if !DIRTY.swap(false, Ordering::Relaxed) {
        return;
    }
    let snapshot = book().lock().expect("node names lock").clone();
    if let Err(error) = state.database.save_local_setting(BOOK_KEY, &snapshot) {
        debug!("node names not saved: {error:#}");
        DIRTY.store(true, Ordering::Relaxed);
    }
}

/// Reads the names of this node and of every live peer of the own network
/// and of each membership into the book.
async fn refresh(state: &GatewayState) {
    note(&state.network.node_id, &state.network.hostname());
    let mut networks = vec![state.network.clone()];
    if let Some(registry) = crate::registry::get() {
        networks.extend(registry.remote_ids().iter().filter_map(|id| registry.get(id)));
    }
    for network in networks {
        for peer in network.alive_peers().await {
            note(&peer.node_id, &peer.hostname);
        }
    }
}

/// Restores the saved book, then keeps it fresh and saved.
pub(crate) fn spawn_node_names(state: GatewayState) {
    tokio::spawn(async move {
        restore(&state);
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(REFRESH_SECS));
        loop {
            tick.tick().await;
            refresh(&state).await;
            save(&state);
        }
    });
}

/// `GET /api/ui/node-names` - `{names: {node_id: name}}`, every machine this
/// node has seen, connected or not.
pub(crate) async fn node_names(_auth: crate::auth::ConnectionAuth, State(_state): State<GatewayState>) -> Response {
    Json(json!({ "names": all() })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::testkit;

    #[tokio::test]
    async fn a_name_outlives_the_machine_and_a_restart() {
        let state = testkit::state_with("names", vec![testkit::peer("aa11bb22", "gpu-box", 8080)]).await;
        refresh(&state).await;
        assert_eq!(name_of("aa11bb22").as_deref(), Some("gpu-box"));
        save(&state);
        book().lock().unwrap().remove("aa11bb22");
        assert_eq!(name_of("aa11bb22"), None);
        restore(&state);
        assert_eq!(name_of("aa11bb22").as_deref(), Some("gpu-box"));
        let answer = testkit::body_of(node_names(crate::auth::ConnectionAuth, State(state.clone())).await).await;
        assert_eq!(answer["names"]["aa11bb22"], "gpu-box");
    }

    #[test]
    fn the_newest_name_wins_and_an_empty_one_records_nothing() {
        note("cc33dd44", "old-name");
        note("cc33dd44", "  ");
        assert_eq!(name_of("cc33dd44").as_deref(), Some("old-name"));
        note("cc33dd44", "new-name");
        assert_eq!(name_of("cc33dd44").as_deref(), Some("new-name"));
    }
}
