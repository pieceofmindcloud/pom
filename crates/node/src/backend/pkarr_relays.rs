//! The pkarr relays this machine falls back on when the Mainline DHT cannot
//! be reached (network privacy spec, 4.2): no IPv4, or outbound UDP blocked.
//!
//! The list, in the order the relays are tried:
//!
//! 1. **the admins of every network this machine is in** - each admin that
//!    hosts the public directory sends its relay URLs over the membership
//!    feed (`FeedFrame::PkarrRelays`), so a member finds its principal again
//!    after the principal's addresses changed;
//! 2. **the directory hosts this machine knows**, with the relay URLs their
//!    host list gives (`directory_hosts::known_pkarr_relays`);
//! 3. **the operator's** (`--pkarr-relays`, `POM_PKARR_RELAYS`): any pkarr
//!    relay, a third party's included. Empty by default: no relay is built in.
//!
//! What 1 and 2 learned is saved in `pom.db` (`LEARNED_KEY`), so a machine
//! that restarts where the DHT does not answer still has somewhere to go.
//! The relays are reached over the gateway's clients: a POM machine's relay
//! with the client pinned to its node id, an operator's with the web PKI.

use crate::gateway::GatewayState;
use crate::pkarr_node::{PkarrRelay, MAX_RELAYS};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// The `local_settings` key of the relays learned from admins and hosts.
pub(crate) const LEARNED_KEY: &str = "pkarr_relays_learned";
/// How often the list is rebuilt.
const REFRESH: Duration = Duration::from_secs(60);

/// Each network's admins' relays, as their feeds last said, by network id.
fn admin_relays() -> &'static Mutex<HashMap<String, Vec<PkarrRelay>>> {
    static ADMINS: OnceLock<Mutex<HashMap<String, Vec<PkarrRelay>>>> = OnceLock::new();
    ADMINS.get_or_init(Default::default)
}

/// An admin of `network_id` sent its relays over the feed. Each relay is
/// pinned to the admin that sent it, whatever node id the frame names.
pub(crate) fn note_admin_relays(network_id: &str, admin_node_id: &str, urls: Vec<String>) {
    let relays = urls
        .into_iter()
        .filter(|url| crate::pkarr_node::relay_base(url).is_some())
        .map(|url| PkarrRelay { url, node_id: Some(admin_node_id.to_string()) });
    let mut map = admin_relays().lock().expect("admin relays");
    let entry = map.entry(network_id.to_string()).or_default();
    entry.retain(|relay| relay.node_id.as_deref() != Some(admin_node_id));
    entry.extend(relays);
}

/// The operator's relays, from a comma separated list.
pub(crate) fn operator_relays(list: &[String]) -> Vec<PkarrRelay> {
    list.iter()
        .map(|url| url.trim())
        .filter(|url| crate::pkarr_node::relay_base(url).is_some())
        .map(|url| PkarrRelay { url: url.to_string(), node_id: None })
        .collect()
}

/// The list in its order: admins, hosts, what was learned before, the
/// operator's; without repeats, capped.
pub(crate) fn compose(
    admins: Vec<PkarrRelay>,
    hosts: Vec<PkarrRelay>,
    saved: Vec<PkarrRelay>,
    operator: Vec<PkarrRelay>,
) -> (Vec<PkarrRelay>, Vec<PkarrRelay>) {
    let mut learned: Vec<PkarrRelay> = Vec::new();
    for relay in admins.into_iter().chain(hosts).chain(saved) {
        if !learned.iter().any(|known| known.url == relay.url) {
            learned.push(relay);
        }
    }
    learned.truncate(MAX_RELAYS);
    let mut all = learned.clone();
    for relay in operator {
        if !all.iter().any(|known| known.url == relay.url) {
            all.push(relay);
        }
    }
    all.truncate(MAX_RELAYS);
    (all, learned)
}

fn saved(state: &GatewayState) -> Vec<PkarrRelay> {
    state
        .database
        .local_setting_json(LEARNED_KEY)
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// One round: rebuild the list, hand it to the pkarr node, save what was
/// learned.
pub(crate) async fn refresh(state: &GatewayState, operator: &[PkarrRelay]) {
    let Some(publisher) = state.pkarr_publisher.as_ref() else {
        return;
    };
    let admins: Vec<PkarrRelay> = admin_relays()
        .lock()
        .expect("admin relays")
        .values()
        .flatten()
        .cloned()
        .collect();
    let hosts = crate::directory_hosts::known_pkarr_relays();
    let (all, learned) = compose(admins, hosts, saved(state), operator.to_vec());
    if learned != saved(state) {
        if let Err(error) = state.database.save_local_setting(LEARNED_KEY, &learned) {
            tracing::debug!("pkarr relays not saved: {error:#}");
        }
    }
    publisher.node().set_relays(all);
}

/// The operator's list from the command line (`--pkarr-relays`), set once
/// at startup.
static OPERATOR: OnceLock<Vec<String>> = OnceLock::new();

pub(crate) fn set_operator_list(list: Vec<String>) {
    let _ = OPERATOR.set(list);
}

/// Installs the relay clients on the pkarr node, then keeps the list fresh
/// for the life of the process.
pub(crate) fn spawn_pkarr_relay_keeper(state: GatewayState) {
    let operator = OPERATOR.get().cloned().unwrap_or_default();
    let Some(publisher) = state.pkarr_publisher.clone() else {
        return;
    };
    let peer_http = state.peer_http.clone();
    let web = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .build()
        .ok();
    publisher.node().set_relay_http(std::sync::Arc::new(move |node_id: Option<&str>| {
        match node_id {
            Some(node_id) => peer_http.for_peer(node_id).ok(),
            None => web.clone(),
        }
    }));
    let operator = operator_relays(&operator);
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(REFRESH);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            refresh(&state, &operator).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relay(url: &str, node: Option<&str>) -> PkarrRelay {
        PkarrRelay { url: url.into(), node_id: node.map(str::to_string) }
    }

    #[test]
    fn admins_come_first_then_hosts_then_saved_then_the_operator() {
        let (all, learned) = compose(
            vec![relay("https://a.example/api/public/pkarr", Some("admin"))],
            vec![
                relay("https://h.example/api/public/pkarr", Some("host")),
                relay("https://a.example/api/public/pkarr", Some("host")),
            ],
            vec![relay("https://old.example/api/public/pkarr", Some("old"))],
            vec![relay("https://op.example/", None)],
        );
        let urls: Vec<_> = all.iter().map(|r| r.url.as_str()).collect();
        assert_eq!(
            urls,
            vec![
                "https://a.example/api/public/pkarr",
                "https://h.example/api/public/pkarr",
                "https://old.example/api/public/pkarr",
                "https://op.example/",
            ]
        );
        // The operator's list is configuration, not something learned.
        assert_eq!(learned.len(), 3);
        assert_eq!(all[0].node_id.as_deref(), Some("admin"));
    }

    #[test]
    fn an_admin_relay_is_pinned_to_the_admin_that_sent_it() {
        note_admin_relays(
            "net-test-pin",
            "admin-1",
            vec!["https://a.example/api/public/pkarr".into(), "not a url".into()],
        );
        note_admin_relays("net-test-pin", "admin-1", vec!["https://b.example/api/public/pkarr".into()]);
        let map = admin_relays().lock().unwrap();
        let relays = map.get("net-test-pin").unwrap();
        assert_eq!(relays.len(), 1);
        assert_eq!(relays[0].url, "https://b.example/api/public/pkarr");
        assert_eq!(relays[0].node_id.as_deref(), Some("admin-1"));
    }

    #[test]
    fn no_relay_is_built_in() {
        assert!(operator_relays(&[]).is_empty());
        assert_eq!(
            operator_relays(&["https://op.example/x".into(), "ftp://no".into()]).len(),
            1
        );
    }
}
