//! The network watch: every [`WATCH_TICK`] it looks at the own network and
//! each membership from this machine's side - machines and admins in sight,
//! this machine's standing there (the feed's `you`), the roster - and writes what
//! changed since the last look into that network's journal
//! (`crate::network_journal`). The explicit events (a join, a leave, a
//! revocation, a key renewal) are written where they happen; this watch
//! catches the slow changes that have no single place: an admin going out of
//! sight, this machine's role changing, a roster adopted from any peer.

use super::*;
use crate::config::EnrollmentRole;
use crate::network_journal::Level;
use serde_json::Value;

/// How often the watch looks.
const WATCH_TICK: Duration = Duration::from_secs(30);
/// How often a member asks its admins what it may see of the deployments
/// (`network_view::refresh_access`), in watch ticks: every 5 minutes.
const ACCESS_EVERY_TICKS: u32 = 10;

/// What the watch compares between looks, for one network.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NetworkView {
    /// Other live machines of the network.
    pub peers: usize,
    pub admin_in_sight: bool,
    /// This machine is an admin of that network's chain.
    pub is_admin: bool,
    /// The role an admin last told this machine it holds there (`you`).
    pub role: Option<EnrollmentRole>,
    /// A worker that may also use the network's models (`workers_consume`).
    pub consumes: bool,
    pub chain_version: String,
    pub principal: String,
    pub admins: usize,
}

/// One entry the watch writes.
pub(crate) type WatchEntry = (Level, &'static str, String, Value);

fn role_name(role: EnrollmentRole) -> &'static str {
    match role {
        EnrollmentRole::Worker => "worker",
        EnrollmentRole::Visitor => "visitor",
    }
}

/// The entries between two looks at one network, and the view to keep for
/// the next look.
pub(crate) fn view_changes(
    before: Option<&NetworkView>,
    now: &NetworkView,
) -> (Vec<WatchEntry>, NetworkView) {
    let mut entries: Vec<WatchEntry> = Vec::new();
    let kept = now.clone();
    let Some(before) = before else {
        let standing = if now.is_admin {
            "this machine is an admin of it".to_string()
        } else {
            match now.role {
                Some(role) => format!("a member as {}", role_name(role)),
                None => "no admin confirmed this machine yet".to_string(),
            }
        };
        entries.push((
            Level::Info,
            "watch.started",
            format!(
                "Watching this network: {} other machine(s) in sight, {}, {}",
                now.peers,
                if now.admin_in_sight { "an admin in sight" } else { "no admin in sight" },
                standing
            ),
            json!({
                "peers": now.peers,
                "admin_in_sight": now.admin_in_sight,
                "trust_version": now.chain_version,
            }),
        ));
        return (entries, kept);
    };
    if before.peers == 0 && now.peers > 0 {
        entries.push((
            Level::Info,
            "peers.seen",
            format!("Sees {} machine(s) of this network", now.peers),
            json!({ "peers": now.peers }),
        ));
    } else if before.peers > 0 && now.peers == 0 {
        entries.push((
            Level::Warn,
            "peers.lost",
            "Lost sight of every machine of this network".to_string(),
            Value::Null,
        ));
    }
    if !now.is_admin {
        if !before.admin_in_sight && now.admin_in_sight {
            entries.push((
                Level::Info,
                "admin.seen",
                "An admin of this network is in sight".to_string(),
                Value::Null,
            ));
        } else if before.admin_in_sight && !now.admin_in_sight {
            entries.push((
                Level::Warn,
                "admin.lost",
                "No admin of this network in sight".to_string(),
                Value::Null,
            ));
        }
        match (before.role, now.role) {
            (None, Some(role)) => entries.push((
                Level::Info,
                "standing.granted",
                format!("An admin confirmed this machine as a {}", role_name(role)),
                json!({ "role": role_name(role) }),
            )),
            (Some(_), None) => entries.push((
                Level::Warn,
                "standing.lost",
                "An admin no longer counts this machine as a member".to_string(),
                Value::Null,
            )),
            (Some(old), Some(role)) if old != role => entries.push((
                Level::Info,
                "standing.changed",
                format!("This machine is now a {}", role_name(role)),
                json!({ "role": role_name(role) }),
            )),
            _ => {}
        }
        if before.role == Some(EnrollmentRole::Worker)
            && now.role == Some(EnrollmentRole::Worker)
            && before.consumes != now.consumes
        {
            entries.push((
                Level::Info,
                "standing.consume",
                if now.consumes {
                    "The network now lets this machine use its models, as a visitor would".to_string()
                } else {
                    "The network no longer lets this machine use its models: it only serves them".to_string()
                },
                json!({ "consumes": now.consumes }),
            ));
        }
    }
    if before.chain_version != now.chain_version {
        let mut summary = format!(
            "Admin roster updated: {} admin(s)",
            now.admins
        );
        if before.principal != now.principal {
            summary.push_str(&format!(
                ", the principal is now {}",
                crate::network::short(&now.principal)
            ));
        } else if before.admins != now.admins {
            summary.push_str(&format!(" (was {})", before.admins));
        }
        entries.push((
            Level::Info,
            "trust.updated",
            summary,
            json!({
                "from": before.chain_version,
                "to": now.chain_version,
                "principal": now.principal,
            }),
        ));
    }
    if before.is_admin != now.is_admin {
        entries.push((
            Level::Info,
            "role.admin",
            if now.is_admin {
                "This machine became an admin of this network".to_string()
            } else {
                "This machine is no longer an admin of this network".to_string()
            },
            Value::Null,
        ));
    }
    (entries, kept)
}

/// How many admins `document` names, the principal included.
fn admin_count(document: &crate::network_authority::AuthorityDocument) -> usize {
    document.admins().len()
}

/// Looks at one network from `context`'s side, with its chain `trust`.
async fn look(
    context: &crate::network::Network,
    trust: &crate::network_authority::NetworkAuthority,
    is_admin: bool,
) -> NetworkView {
    let document = trust.document();
    let others: Vec<_> = context
        .alive_peers()
        .await
        .into_iter()
        .filter(|peer| peer.node_id != context.node_id)
        .collect();
    let admin_in_sight = others.iter().any(|peer| {
        peer.gateway_port.is_some()
            && crate::network_authority::is_admin_key(&document, &peer.node_id, &peer.pubkey)
    });
    let own = if is_admin { None } else { context.own_status().filter(|own| own.member) };
    let role = own.and_then(|own| own.role);
    let consumes = own.is_some_and(|own| own.consume) && role == Some(EnrollmentRole::Worker);
    NetworkView {
        peers: others.len(),
        admin_in_sight,
        is_admin,
        role,
        consumes,
        chain_version: crate::network_authority::version_of(&document),
        principal: document.principal().node_id.clone(),
        admins: admin_count(&document),
    }
}

/// Starts the watch over the own network and every membership.
pub(crate) fn spawn_network_watch(state: GatewayState) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(WATCH_TICK);
        let mut views: std::collections::HashMap<String, NetworkView> =
            std::collections::HashMap::new();
        let mut tick: u32 = 0;
        loop {
            ticker.tick().await;
            tick = tick.wrapping_add(1);
            let ask_access = tick % ACCESS_EVERY_TICKS == 1;
            let mut seen = Vec::new();
            if !state.network.is_detached() {
                let id = crate::network_journal::network_of(&state);
                let view = look(&state.network, &state.admin_trust, is_admin(&state)).await;
                if ask_access
                    && !view.is_admin
                    && view.admin_in_sight
                    && !super::membership_feed::feed_is_live(&id)
                {
                    crate::network_view::refresh_access(&state, &id, None).await;
                }
                seen.push((id, view));
            }
            if let Some(registry) = crate::registry::get() {
                for id in registry.remote_ids() {
                    let Some(context) = registry.get(&id) else { continue };
                    if context.is_detached() {
                        continue;
                    }
                    let Some((_, trust)) = context.admission_parts() else { continue };
                    let view = look(&context, &trust, false).await;
                    if ask_access && view.admin_in_sight && !super::membership_feed::feed_is_live(id.as_str()) {
                        crate::network_view::refresh_access(&state, id.as_str(), Some(&id)).await;
                    }
                    seen.push((id.as_str().to_string(), view));
                }
            }
            let live: std::collections::HashSet<String> =
                seen.iter().map(|(id, _)| id.clone()).collect();
            // A network left or ended starts afresh if it comes back.
            views.retain(|id, _| live.contains(id));
            for (id, view) in seen {
                let (entries, kept) = view_changes(views.get(&id), &view);
                for (level, kind, summary, detail) in entries {
                    crate::network_journal::note_in(&state, &id, level, kind, &summary, detail);
                }
                views.insert(id, kept);
            }
        }
    });
}

#[cfg(test)]
mod network_watch_tests {
    use super::*;

    fn view() -> NetworkView {
        NetworkView {
            peers: 2,
            admin_in_sight: true,
            is_admin: false,
            role: Some(EnrollmentRole::Visitor),
            consumes: false,
            chain_version: "1.0".into(),
            principal: "p".repeat(64),
            admins: 1,
        }
    }

    fn kinds(entries: &[WatchEntry]) -> Vec<&'static str> {
        entries.iter().map(|(_, kind, _, _)| *kind).collect()
    }

    #[test]
    fn the_first_look_writes_where_the_machine_stands() {
        let (entries, kept) = view_changes(None, &view());
        assert_eq!(kinds(&entries), vec!["watch.started"]);
        assert!(entries[0].2.contains("a member as visitor"));
        assert_eq!(kept, view());
    }

    #[test]
    fn nothing_changed_writes_nothing() {
        let (entries, _) = view_changes(Some(&view()), &view());
        assert!(entries.is_empty());
    }

    #[test]
    fn losing_the_admins_and_the_standing_is_written_as_warnings() {
        let mut now = view();
        now.admin_in_sight = false;
        now.peers = 0;
        now.role = None;
        let (entries, _) = view_changes(Some(&view()), &now);
        assert_eq!(kinds(&entries), vec!["peers.lost", "admin.lost", "standing.lost"]);
        assert!(entries.iter().all(|(level, ..)| *level == Level::Warn));
        // And coming back is written too.
        let (entries, _) = view_changes(Some(&now), &view());
        assert_eq!(kinds(&entries), vec!["peers.seen", "admin.seen", "standing.granted"]);
    }

    #[test]
    fn a_new_role_and_a_new_roster_are_written() {
        let mut now = view();
        now.role = Some(EnrollmentRole::Worker);
        now.chain_version = "2.0".into();
        now.admins = 2;
        let (entries, _) = view_changes(Some(&view()), &now);
        assert_eq!(kinds(&entries), vec!["standing.changed", "trust.updated"]);
        assert!(entries[1].2.contains("2 admin(s) (was 1)"));
    }

    #[test]
    fn a_worker_hears_when_the_network_lets_it_use_the_models() {
        let mut before = view();
        before.role = Some(EnrollmentRole::Worker);
        let mut now = before.clone();
        now.consumes = true;
        let (entries, _) = view_changes(Some(&before), &now);
        assert_eq!(kinds(&entries), vec!["standing.consume"]);
        assert!(entries[0].2.contains("now lets"));
        let (entries, _) = view_changes(Some(&now), &before);
        assert!(entries[0].2.contains("no longer"));
    }

    #[test]
    fn an_admin_is_not_told_about_admins_or_its_standing() {
        let mut before = view();
        before.is_admin = true;
        before.role = None;
        let mut now = before.clone();
        now.admin_in_sight = false;
        let (entries, _) = view_changes(Some(&before), &now);
        assert!(entries.is_empty());
    }
}
