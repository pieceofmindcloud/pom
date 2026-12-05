//! Which network each inference session belongs to (spec 2026-11-28,
//! section 4, plan task 2.3).
//!
//! A machine may serve layers for its own network and for remote worker
//! memberships at once. Each hop's caller is already checked against the
//! network the call names (`auth::caller_is_member`), but a session id alone
//! would let a member of network B drive a session opened for network A. So
//! the prefill that opens a session binds it to the network the call named,
//! and every later call for that session must name the same network.
//!
//! Nothing travels in the inference frames (`frame/v1-batch` is unchanged):
//! the network comes from the call itself (`registry::CallNetwork`, from the
//! network header). A session nobody bound - opened before this node
//! restarted, or by a path that predates this table - is not refused.

use crate::memberships::NetworkId;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// The most bindings kept. Sessions end with a release; a caller that never
/// releases must not grow the table forever, so the oldest go first.
const MAX_BINDINGS: usize = 16_384;

/// `None` is the own network.
type Owner = Option<NetworkId>;

#[derive(Default)]
pub(crate) struct SessionNetworks {
    bindings: Mutex<HashMap<String, (Owner, Instant)>>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct WrongNetwork {
    pub session_id: String,
}

impl SessionNetworks {
    /// Checks every session of a call against the network it names. A
    /// prefill binds the sessions it does not know yet; any other call only
    /// checks. Nothing is bound when one session is refused.
    pub(crate) fn admit(
        &self,
        owner: Owner,
        sessions: &[String],
        opens: bool,
    ) -> Result<(), WrongNetwork> {
        let mut bindings = self.bindings.lock().unwrap_or_else(|e| e.into_inner());
        for sid in sessions {
            if let Some((bound, _)) = bindings.get(sid) {
                if bound != &owner {
                    return Err(WrongNetwork {
                        session_id: sid.clone(),
                    });
                }
            }
        }
        if opens {
            let now = Instant::now();
            for sid in sessions {
                bindings
                    .entry(sid.clone())
                    .and_modify(|entry| entry.1 = now)
                    .or_insert((owner.clone(), now));
            }
            while bindings.len() > MAX_BINDINGS {
                let Some(oldest) = bindings
                    .iter()
                    .min_by_key(|(_, (_, at))| *at)
                    .map(|(sid, _)| sid.clone())
                else {
                    break;
                };
                bindings.remove(&oldest);
            }
        }
        Ok(())
    }

    /// The network a session was opened for: `None` is the own network or
    /// a session nobody bound.
    pub(crate) fn network_of(&self, sid: &str) -> Option<NetworkId> {
        let bindings = self.bindings.lock().unwrap_or_else(|e| e.into_inner());
        bindings.get(sid).and_then(|(owner, _)| owner.clone())
    }

    /// Forgets a released session.
    pub(crate) fn forget(&self, sessions: &[String]) {
        let mut bindings = self.bindings.lock().unwrap_or_else(|e| e.into_inner());
        for sid in sessions {
            bindings.remove(sid);
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.bindings.lock().unwrap().len()
    }
}

pub(crate) fn global() -> &'static SessionNetworks {
    static TABLE: OnceLock<SessionNetworks> = OnceLock::new();
    TABLE.get_or_init(SessionNetworks::default)
}

/// What a route does to a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SessionCall {
    Opens,
    Uses,
    Releases,
    /// No session in the body (health, cache clear).
    None,
}

pub(crate) fn call_kind(path: &str) -> SessionCall {
    match path {
        "/v1/prefill" => SessionCall::Opens,
        "/v1/step"
        | "/v1/step-stream"
        | "/v1/session/rewind"
        | "/v1/session/rollback"
        | "/v1/session/slot" => SessionCall::Uses,
        "/v1/session/release" => SessionCall::Releases,
        _ => SessionCall::None,
    }
}

/// The session ids a call's body names, without touching any tensor: the
/// item headers of a batch frame (`[4B length][JSON header][payload]`), or
/// the `session_id` of a JSON body.
pub(crate) fn session_ids(body: &[u8]) -> Vec<String> {
    #[derive(serde::Deserialize)]
    struct Item {
        session_id: String,
    }
    #[derive(serde::Deserialize)]
    struct Header {
        items: Vec<Item>,
    }
    #[derive(serde::Deserialize)]
    struct Json {
        session_id: String,
    }
    if let Ok(json) = serde_json::from_slice::<Json>(body) {
        return vec![json.session_id];
    }
    if body.len() >= 4 {
        let len = u32::from_be_bytes([body[0], body[1], body[2], body[3]]) as usize;
        if let Some(head) = body.get(4..4usize.saturating_add(len)) {
            if let Ok(header) = serde_json::from_slice::<Header>(head) {
                return header
                    .items
                    .into_iter()
                    .map(|item| item.session_id)
                    .collect();
            }
            #[derive(serde::Deserialize)]
            struct Single {
                #[serde(default)]
                session_id: Option<String>,
                #[serde(default)]
                meta: Option<Json>,
            }
            if let Ok(single) = serde_json::from_slice::<Single>(head) {
                if let Some(sid) = single.session_id.or(single.meta.map(|m| m.session_id)) {
                    return vec![sid];
                }
            }
        }
    }
    Vec::new()
}

/// The check for one call: the route, the network the call named and the
/// body. `Err` names the session that belongs to another network.
pub(crate) fn check_call(
    table: &SessionNetworks,
    path: &str,
    named: Option<&crate::registry::CallNetwork>,
    body: &[u8],
) -> Result<(), WrongNetwork> {
    let kind = call_kind(path);
    if kind == SessionCall::None {
        return Ok(());
    }
    let sessions = session_ids(body);
    if sessions.is_empty() {
        return Ok(());
    }
    let owner = named.map(|n| n.0.clone());
    table.admit(owner, &sessions, kind == SessionCall::Opens)?;
    if kind == SessionCall::Releases {
        table.forget(&sessions);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b() -> Option<crate::registry::CallNetwork> {
        Some(crate::registry::CallNetwork(NetworkId::new("b")))
    }

    fn frame(sids: &[&str]) -> Vec<u8> {
        let items: Vec<serde_json::Value> = sids
            .iter()
            .map(|sid| serde_json::json!({"item_id": "i", "session_id": sid, "shape": [0], "dtype": "f16", "offset": 0, "len": 0}))
            .collect();
        let head = serde_json::to_vec(&serde_json::json!({
            "frame_version": 1, "kind": "prefill", "batch_id": "x", "items": items
        }))
        .unwrap();
        let mut out = (head.len() as u32).to_be_bytes().to_vec();
        out.extend(head);
        out.extend([1u8, 2, 3]);
        out
    }

    #[test]
    fn session_ids_come_from_frames_and_json() {
        assert_eq!(session_ids(&frame(&["s1", "s2"])), vec!["s1", "s2"]);
        assert_eq!(session_ids(br#"{"session_id":"s3","n":1}"#), vec!["s3"]);
        assert!(session_ids(b"garbage").is_empty());
    }

    #[test]
    fn a_member_of_b_cannot_step_a_session_opened_for_the_own_network() {
        let table = SessionNetworks::default();
        check_call(&table, "/v1/prefill", None, &frame(&["s"])).unwrap();
        assert_eq!(
            check_call(&table, "/v1/step", b().as_ref(), &frame(&["s"])),
            Err(WrongNetwork {
                session_id: "s".into()
            })
        );
        check_call(&table, "/v1/step", None, &frame(&["s"])).unwrap();
        // Nor reopen it under its own network.
        assert!(check_call(&table, "/v1/prefill", b().as_ref(), &frame(&["s"])).is_err());
    }

    #[test]
    fn a_session_opened_for_b_belongs_to_b_until_released() {
        let table = SessionNetworks::default();
        check_call(&table, "/v1/prefill", b().as_ref(), &frame(&["s"])).unwrap();
        assert!(check_call(&table, "/v1/session/rewind", None, br#"{"session_id":"s"}"#).is_err());
        assert!(check_call(
            &table,
            "/v1/session/release",
            None,
            br#"{"session_id":"s"}"#
        )
        .is_err());
        check_call(
            &table,
            "/v1/session/release",
            b().as_ref(),
            br#"{"session_id":"s"}"#,
        )
        .unwrap();
        assert_eq!(table.len(), 0);
        // Released: the id is free again.
        check_call(&table, "/v1/prefill", None, &frame(&["s"])).unwrap();
    }

    #[test]
    fn a_batch_with_one_foreign_session_binds_nothing() {
        let table = SessionNetworks::default();
        check_call(&table, "/v1/prefill", b().as_ref(), &frame(&["taken"])).unwrap();
        assert!(check_call(&table, "/v1/prefill", None, &frame(&["fresh", "taken"])).is_err());
        assert_eq!(table.len(), 1);
    }

    #[test]
    fn an_unbound_session_is_not_refused() {
        let table = SessionNetworks::default();
        check_call(&table, "/v1/step", b().as_ref(), &frame(&["unknown"])).unwrap();
        check_call(&table, "/v1/session/cache/clear", b().as_ref(), b"{}").unwrap();
    }

    #[test]
    fn the_table_stays_bounded() {
        let table = SessionNetworks::default();
        let sids: Vec<String> = (0..MAX_BINDINGS + 10).map(|i| format!("s{i}")).collect();
        table.admit(None, &sids, true).unwrap();
        assert!(table.len() <= MAX_BINDINGS);
    }

    #[test]
    fn a_session_names_the_network_that_opened_it() {
        let table = SessionNetworks::default();
        check_call(&table, "/v1/prefill", b().as_ref(), &frame(&["sb"])).unwrap();
        check_call(&table, "/v1/prefill", None, &frame(&["so"])).unwrap();
        assert_eq!(table.network_of("sb"), Some(NetworkId::new("b")));
        assert_eq!(table.network_of("so"), None);
        assert_eq!(table.network_of("never"), None);
    }
}
