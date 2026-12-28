//! What this machine did to be found and to find others: pkarr (its own
//! record, lookups, the pkarr relays it falls back on), the iroh relays its
//! endpoint holds, and the public directory hosts it syncs with or serves.
//!
//! Three readers, one store, all in memory and lost on restart:
//!
//! - **the status** (`GET /api/ui/discovery`, My Machine's Discovery card):
//!   per part, what it does now and when it last worked or failed, with the
//!   host or relay of each outcome ([`snapshot`]);
//! - **the events** (the Logs screen's Discovery source, `logs_read`): the
//!   newest [`KEEP`] things that happened, each tagged with its part and the
//!   host or relay it involved ([`event`], [`lines`]); a repeat of the newest
//!   event within [`FOLD_MS`] is folded into it;
//! - **the alerts** ([`spawn_discovery_alerts`]): a failure that lasts goes
//!   into the own network's timeline once, and its recovery after it.
//!
//! It names keys and host or relay URLs, never a member's private address,
//! and a directory host keeps only counters of what it serves: nothing here
//! says who published which key (network privacy spec, 6.4).
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

/// The Logs screen's source of these events (`GET /api/ui/logs/read`).
pub(crate) const LOG_SOURCE: &str = "discovery";
/// Events kept.
pub(crate) const KEEP: usize = 500;
/// A repeat of the newest event within this window is folded into it.
pub(crate) const FOLD_MS: i64 = 10 * 60 * 1000;
/// Lookups the status keeps.
const LOOKUPS_KEPT: usize = 20;
/// How long a failure lasts before it becomes an alert.
pub(crate) const PKARR_ALERT_MS: i64 = 10 * 60 * 1000;
pub(crate) const RELAY_ALERT_MS: i64 = 10 * 60 * 1000;
pub(crate) const DIRECTORY_ALERT_MS: i64 = 60 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Part {
    Pkarr,
    Relay,
    Directory,
}

impl Part {
    fn as_str(self) -> &'static str {
        match self {
            Self::Pkarr => "pkarr",
            Self::Relay => "relay",
            Self::Directory => "directory",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Level {
    Info,
    Warn,
}

impl Level {
    fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warn => "warn",
        }
    }
}

/// One thing that happened.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Event {
    pub at_ms: i64,
    /// When the last repeat folded into it happened.
    pub last_at_ms: i64,
    pub repeats: u32,
    pub part: Part,
    pub level: Level,
    pub text: String,
    /// The host or relay URL, or the key, it involved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}

/// When something last worked and last failed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Outcome {
    pub last_ok_ms: Option<i64>,
    pub last_error_ms: Option<i64>,
    pub last_error: Option<String>,
    /// Since when it has failed without working once; `None` while it works.
    pub failing_since_ms: Option<i64>,
}

impl Outcome {
    fn ok(&mut self, now: i64) {
        self.last_ok_ms = Some(now);
        self.failing_since_ms = None;
    }

    fn failed(&mut self, now: i64, error: &str) {
        self.last_error_ms = Some(now);
        self.last_error = Some(error.to_string());
        self.failing_since_ms.get_or_insert(now);
    }
}

/// One pkarr lookup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Lookup {
    pub at_ms: i64,
    pub key: String,
    pub found: bool,
    /// `dht`, or the pkarr relay that answered (or was tried).
    pub via: String,
    pub ms: u64,
}

/// A pkarr relay of the fallback list.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct PkarrRelayState {
    pub url: String,
    /// `admin`, `host`, `saved` or `operator`.
    pub source: String,
    /// The admin that sent it, for `admin`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    #[serde(flatten)]
    pub outcome: Outcome,
}

/// One directory host, as this machine dealt with it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct HostState {
    /// Its first public address, `ip:port`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    pub sync: Outcome,
    pub push: Outcome,
    /// Records this machine took from it in the last sync.
    pub records_taken: usize,
}

#[derive(Debug, Default)]
struct Status {
    publish: Outcome,
    /// `dht`, or the pkarr relay the last record went through.
    published_via: Option<String>,
    record: Option<Value>,
    retired_at_ms: Option<i64>,
    dht_reachable: Option<bool>,
    lookups: VecDeque<Lookup>,
    pkarr_relays: BTreeMap<String, PkarrRelayState>,
    /// The relays the endpoint holds a live connection to.
    relays_connected: Vec<String>,
    /// Whether the endpoint should hold one (some relay is configured).
    relays_expected: bool,
    no_relay_since_ms: Option<i64>,
    hosts: BTreeMap<String, HostState>,
    /// Since when no directory host has answered: the first failure after
    /// the last answer.
    no_host_since_ms: Option<i64>,
    last_push_ms: Option<i64>,
    last_push_hosts: Vec<String>,
}

#[derive(Default)]
struct Store {
    events: VecDeque<Event>,
    status: Status,
}

fn store() -> &'static Mutex<Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE.get_or_init(Default::default)
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn push_event(
    store: &mut Store,
    now: i64,
    part: Part,
    level: Level,
    text: String,
    host: Option<String>,
) {
    if let Some(last) = store.events.back_mut() {
        if last.part == part
            && last.level == level
            && last.text == text
            && last.host == host
            && now - last.last_at_ms <= FOLD_MS
        {
            last.repeats = last.repeats.saturating_add(1);
            last.last_at_ms = now;
            return;
        }
    }
    store.events.push_back(Event {
        at_ms: now,
        last_at_ms: now,
        repeats: 0,
        part,
        level,
        text,
        host,
    });
    while store.events.len() > KEEP {
        store.events.pop_front();
    }
}

/// Records one event.
pub(crate) fn event(part: Part, level: Level, text: impl Into<String>, host: Option<&str>) {
    let mut store = store().lock().expect("discovery log");
    push_event(
        &mut store,
        now_ms(),
        part,
        level,
        text.into(),
        host.map(str::to_owned),
    );
}

/// The events, oldest first.
pub(crate) fn events() -> Vec<Event> {
    store()
        .lock()
        .expect("discovery log")
        .events
        .iter()
        .cloned()
        .collect()
}

/// The events as the Logs screen's terminal draws them:
/// `{source, time, level, text}`, oldest first.
pub(crate) fn lines() -> Vec<Value> {
    events()
        .into_iter()
        .map(|event| {
            let time = chrono::DateTime::from_timestamp_millis(event.at_ms)
                .map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
                .unwrap_or_default();
            let mut text = event.text;
            if let Some(host) = &event.host {
                text = format!("{text} - {host}");
            }
            if event.repeats > 0 {
                text = format!("{text} (x{})", event.repeats + 1);
            }
            json!({
                "source": event.part.as_str(),
                "time": time,
                "level": event.level.as_str(),
                "text": text,
            })
        })
        .collect()
}

// ── pkarr ────────────────────────────────────────────────────────────────────

/// This machine's record went out, over the DHT (`via: None`) or a relay.
pub(crate) fn pkarr_published(record: &str, via: Option<&str>) {
    let now = now_ms();
    let mut store = store().lock().expect("discovery log");
    let changed = store.status.record.as_ref().map(Value::to_string)
        != serde_json::from_str::<Value>(record)
            .ok()
            .map(|v| v.to_string());
    let recovering = store.status.publish.failing_since_ms.is_some();
    store.status.publish.ok(now);
    store.status.published_via = Some(via.unwrap_or("dht").to_string());
    store.status.record = serde_json::from_str(record).ok();
    store.status.retired_at_ms = None;
    if let Some(relay) = via {
        if let Some(entry) = store.status.pkarr_relays.get_mut(relay) {
            entry.outcome.ok(now);
        }
    }
    let text = match (recovering, changed) {
        (true, _) => "record published again",
        (false, true) => "record published",
        (false, false) => "record refreshed",
    };
    push_event(
        &mut store,
        now,
        Part::Pkarr,
        Level::Info,
        text.to_string(),
        Some(via.unwrap_or("dht").to_string()),
    );
}

/// Publishing this machine's record failed.
pub(crate) fn pkarr_publish_failed(error: &str) {
    let now = now_ms();
    let mut store = store().lock().expect("discovery log");
    store.status.publish.failed(now, error);
    push_event(
        &mut store,
        now,
        Part::Pkarr,
        Level::Warn,
        format!("record not published: {error}"),
        None,
    );
}

/// The record was emptied (the machine turned direct-only).
pub(crate) fn pkarr_retired() {
    let now = now_ms();
    let mut store = store().lock().expect("discovery log");
    store.status.retired_at_ms = Some(now);
    store.status.record = None;
    push_event(
        &mut store,
        now,
        Part::Pkarr,
        Level::Info,
        "record retired".to_string(),
        None,
    );
}

/// Whether the DHT answers this machine, when that changes.
pub(crate) fn pkarr_dht(reachable: bool) {
    let mut store = store().lock().expect("discovery log");
    if store.status.dht_reachable == Some(reachable) {
        return;
    }
    store.status.dht_reachable = Some(reachable);
    let (level, text) = if reachable {
        (Level::Info, "the DHT answers")
    } else {
        (
            Level::Warn,
            "the DHT does not answer: publishing and looking up through pkarr relays",
        )
    };
    push_event(
        &mut store,
        now_ms(),
        Part::Pkarr,
        level,
        text.to_string(),
        None,
    );
}

/// One pkarr relay answered a publish or a lookup, or did not.
pub(crate) fn pkarr_relay_outcome(url: &str, error: Option<&str>) {
    let now = now_ms();
    let mut store = store().lock().expect("discovery log");
    let entry = store
        .status
        .pkarr_relays
        .entry(url.to_string())
        .or_insert_with(|| PkarrRelayState {
            url: url.to_string(),
            source: "unknown".to_string(),
            ..Default::default()
        });
    match error {
        None => entry.outcome.ok(now),
        Some(error) => {
            entry.outcome.failed(now, error);
            let error = error.to_string();
            push_event(
                &mut store,
                now,
                Part::Pkarr,
                Level::Warn,
                format!("pkarr relay failed: {error}"),
                Some(url.to_string()),
            );
        }
    }
}

/// The fallback list was rebuilt: `(url, source, admin node id)` in order.
pub(crate) fn set_pkarr_relays(relays: Vec<(String, &'static str, Option<String>)>) {
    let mut store = store().lock().expect("discovery log");
    let mut next = BTreeMap::new();
    let mut added = Vec::new();
    for (url, source, node_id) in relays {
        let outcome = store
            .status
            .pkarr_relays
            .get(&url)
            .map(|known| known.outcome.clone())
            .unwrap_or_else(|| {
                added.push(url.clone());
                Outcome::default()
            });
        next.insert(
            url.clone(),
            PkarrRelayState {
                url,
                source: source.to_string(),
                node_id,
                outcome,
            },
        );
    }
    store.status.pkarr_relays = next;
    let now = now_ms();
    for url in added {
        push_event(
            &mut store,
            now,
            Part::Pkarr,
            Level::Info,
            "pkarr relay added to the fallback list".to_string(),
            Some(url),
        );
    }
}

/// One lookup by key.
pub(crate) fn pkarr_lookup(key: &str, found: bool, via: Option<&str>, ms: u64) {
    let now = now_ms();
    let mut store = store().lock().expect("discovery log");
    let via = via.unwrap_or("dht").to_string();
    store.status.lookups.push_front(Lookup {
        at_ms: now,
        key: key.to_string(),
        found,
        via: via.clone(),
        ms,
    });
    store.status.lookups.truncate(LOOKUPS_KEPT);
    let text = if found {
        format!("lookup of {key}: found in {ms} ms")
    } else {
        format!("lookup of {key}: nothing found ({ms} ms)")
    };
    push_event(
        &mut store,
        now,
        Part::Pkarr,
        if found { Level::Info } else { Level::Warn },
        text,
        Some(via),
    );
}

// ── iroh relays ──────────────────────────────────────────────────────────────

/// The relays the endpoint holds a connection to now, and whether it should
/// hold one. Logs each relay gained or lost.
pub(crate) fn set_relays(connected: Vec<String>, expected: bool) {
    let now = now_ms();
    let mut store = store().lock().expect("discovery log");
    let before = std::mem::take(&mut store.status.relays_connected);
    for url in connected.iter().filter(|url| !before.contains(url)) {
        push_event(
            &mut store,
            now,
            Part::Relay,
            Level::Info,
            "connected to relay".to_string(),
            Some(url.clone()),
        );
    }
    for url in before.iter().filter(|url| !connected.contains(url)) {
        push_event(
            &mut store,
            now,
            Part::Relay,
            Level::Warn,
            "relay connection lost".to_string(),
            Some(url.clone()),
        );
    }
    store.status.relays_connected = connected;
    store.status.relays_expected = expected;
    if expected && store.status.relays_connected.is_empty() {
        store.status.no_relay_since_ms.get_or_insert(now);
    } else {
        store.status.no_relay_since_ms = None;
    }
}

// ── Directory hosts ──────────────────────────────────────────────────────────

/// A sync with `host` (its id) answered or did not.
pub(crate) fn directory_synced(
    host: &str,
    address: Option<String>,
    ok: bool,
    records_taken: usize,
) {
    let now = now_ms();
    let mut store = store().lock().expect("discovery log");
    let entry = store.status.hosts.entry(host.to_string()).or_default();
    if address.is_some() {
        entry.address = address;
    }
    if ok {
        entry.sync.ok(now);
        entry.records_taken = records_taken;
        store.status.no_host_since_ms = None;
    } else {
        entry.sync.failed(now, "did not answer");
        store.status.no_host_since_ms.get_or_insert(now);
    }
    let (level, text) = match (ok, records_taken) {
        (true, 0) => (Level::Info, "synced with directory host".to_string()),
        (true, n) => (
            Level::Info,
            format!("synced with directory host: {n} record(s) taken"),
        ),
        (false, _) => (Level::Warn, "directory host did not answer".to_string()),
    };
    push_event(
        &mut store,
        now,
        Part::Directory,
        level,
        text,
        Some(host.to_string()),
    );
}

/// This network's record was pushed: one call per host tried.
pub(crate) fn directory_pushed(host: &str, address: Option<String>, delivered: bool) {
    let now = now_ms();
    let mut store = store().lock().expect("discovery log");
    let entry = store.status.hosts.entry(host.to_string()).or_default();
    if address.is_some() {
        entry.address = address;
    }
    if delivered {
        entry.push.ok(now);
        store.status.no_host_since_ms = None;
    } else {
        entry.push.failed(now, "did not take the record");
        store.status.no_host_since_ms.get_or_insert(now);
    }
    let (level, text) = if delivered {
        (Level::Info, "network record pushed to directory host")
    } else {
        (
            Level::Warn,
            "directory host did not take the network record",
        )
    };
    push_event(
        &mut store,
        now,
        Part::Directory,
        level,
        text.to_string(),
        Some(host.to_string()),
    );
}

/// A push round ended, with the hosts that took the record.
pub(crate) fn directory_push_done(hosts: Vec<String>) {
    let mut store = store().lock().expect("discovery log");
    store.status.last_push_ms = Some(now_ms());
    store.status.last_push_hosts = hosts;
}

/// This machine announced itself on the rendezvous as a host, or failed to.
pub(crate) fn directory_announced(error: Option<&str>) {
    match error {
        None => event(
            Part::Directory,
            Level::Info,
            "announced as a directory host on the rendezvous",
            None,
        ),
        Some(error) => event(
            Part::Directory,
            Level::Warn,
            format!("rendezvous announce failed: {error}"),
            None,
        ),
    }
}

// ── What a directory host serves: counters only ──────────────────────────────

#[derive(Default)]
struct Served {
    records_taken: AtomicU64,
    records_rate_limited: AtomicU64,
    records_full: AtomicU64,
    records_refused: AtomicU64,
    pkarr_puts: AtomicU64,
    pkarr_gets: AtomicU64,
    pkarr_not_found: AtomicU64,
    pkarr_rate_limited: AtomicU64,
    pkarr_refused: AtomicU64,
}

fn served() -> &'static Served {
    static SERVED: OnceLock<Served> = OnceLock::new();
    SERVED.get_or_init(Default::default)
}

/// What a record POST from another network came to.
#[derive(Debug, Clone, Copy)]
pub(crate) enum RecordAnswer {
    Taken,
    RateLimited,
    Full,
    Refused,
}

pub(crate) fn served_record(answer: RecordAnswer) {
    let counter = match answer {
        RecordAnswer::Taken => &served().records_taken,
        RecordAnswer::RateLimited => &served().records_rate_limited,
        RecordAnswer::Full => &served().records_full,
        RecordAnswer::Refused => &served().records_refused,
    };
    counter.fetch_add(1, Ordering::Relaxed);
}

/// What a pkarr relay request came to.
#[derive(Debug, Clone, Copy)]
pub(crate) enum RelayAnswer {
    Put,
    Get,
    NotFound,
    RateLimited,
    Refused,
}

pub(crate) fn served_pkarr(answer: RelayAnswer) {
    let counter = match answer {
        RelayAnswer::Put => &served().pkarr_puts,
        RelayAnswer::Get => &served().pkarr_gets,
        RelayAnswer::NotFound => &served().pkarr_not_found,
        RelayAnswer::RateLimited => &served().pkarr_rate_limited,
        RelayAnswer::Refused => &served().pkarr_refused,
    };
    counter.fetch_add(1, Ordering::Relaxed);
}

fn served_view() -> Value {
    let s = served();
    let n = |c: &AtomicU64| c.load(Ordering::Relaxed);
    json!({
        "records": {
            "taken": n(&s.records_taken),
            "rate_limited": n(&s.records_rate_limited),
            "full": n(&s.records_full),
            "refused": n(&s.records_refused),
        },
        "pkarr_relay": {
            "puts": n(&s.pkarr_puts),
            "gets": n(&s.pkarr_gets),
            "not_found": n(&s.pkarr_not_found),
            "rate_limited": n(&s.pkarr_rate_limited),
            "refused": n(&s.pkarr_refused),
        },
    })
}

// ── The status ───────────────────────────────────────────────────────────────

/// The parts as `GET /api/ui/discovery` answers them; the route adds what
/// only the gateway knows (settings, the relay server, the hosts' list).
pub(crate) fn snapshot() -> Value {
    let store = store().lock().expect("discovery log");
    let status = &store.status;
    json!({
        "pkarr": {
            "publish": status.publish,
            "published_via": status.published_via,
            "record": status.record,
            "retired_at_ms": status.retired_at_ms,
            "dht_reachable": status.dht_reachable,
            "lookups": status.lookups,
            "relays": status.pkarr_relays.values().collect::<Vec<_>>(),
        },
        "relay": {
            "connected": status.relays_connected,
            "expected": status.relays_expected,
            "no_relay_since_ms": status.no_relay_since_ms,
        },
        "directory": {
            "hosts": status.hosts,
            "no_host_since_ms": status.no_host_since_ms,
            "last_push_ms": status.last_push_ms,
            "last_push_hosts": status.last_push_hosts,
            "served": served_view(),
        },
    })
}

// ── Alerts ───────────────────────────────────────────────────────────────────

/// A lasting failure, as the alerts see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failing {
    pub kind: &'static str,
    pub summary: String,
}

/// What fails for longer than its alert window at `now`, from the status:
/// pkarr publishing, the relay connection the endpoint should hold, and the
/// directory hosts (none answered since a failure).
pub(crate) fn lasting_failures(now: i64) -> Vec<Failing> {
    let store = store().lock().expect("discovery log");
    let status = &store.status;
    let mut out = Vec::new();
    if let Some(since) = status
        .publish
        .failing_since_ms
        .filter(|since| now - since >= PKARR_ALERT_MS)
    {
        out.push(Failing {
            kind: "discovery.pkarr",
            summary: format!(
                "pkarr publishing has failed for {} minutes: {}",
                (now - since) / 60_000,
                status.publish.last_error.clone().unwrap_or_default()
            ),
        });
    }
    if let Some(since) = status
        .no_relay_since_ms
        .filter(|since| now - since >= RELAY_ALERT_MS)
    {
        out.push(Failing {
            kind: "discovery.relay",
            summary: format!("no relay connection for {} minutes", (now - since) / 60_000),
        });
    }
    if let Some(since) = status
        .no_host_since_ms
        .filter(|since| now - since >= DIRECTORY_ALERT_MS)
    {
        out.push(Failing {
            kind: "discovery.directory",
            summary: format!(
                "no directory host has answered for {} minutes",
                (now - since) / 60_000
            ),
        });
    }
    out
}

/// The kinds the alerts write, and what each writes when it recovers.
pub(crate) const ALERT_KINDS: &[(&str, &str)] = &[
    ("discovery.pkarr", "pkarr publishing works again"),
    ("discovery.relay", "a relay connection is back"),
    ("discovery.directory", "a directory host answers again"),
];

/// Writes a lasting failure into the own network's timeline once, and its
/// recovery once it is over. Checks every minute for the life of the
/// process.
pub(crate) fn spawn_discovery_alerts(state: crate::gateway::GatewayState) {
    tokio::spawn(async move {
        let mut open: Vec<&'static str> = Vec::new();
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(60));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            let failing = lasting_failures(now_ms());
            for (kind, recovered) in ALERT_KINDS {
                let now_failing = failing.iter().find(|f| f.kind == *kind);
                match (now_failing, open.contains(kind)) {
                    (Some(failure), false) => {
                        open.push(kind);
                        crate::network_journal::note(
                            &state,
                            crate::network_journal::Level::Warn,
                            kind,
                            &failure.summary,
                            Value::Null,
                        );
                    }
                    (None, true) => {
                        open.retain(|k| k != kind);
                        crate::network_journal::note(
                            &state,
                            crate::network_journal::Level::Info,
                            kind,
                            recovered,
                            Value::Null,
                        );
                    }
                    _ => {}
                }
            }
        }
    });
}

#[cfg(test)]
pub(crate) fn reset() {
    let mut store = store().lock().expect("discovery log");
    *store = Store::default();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The store is process-wide: these tests take turns.
    fn turn() -> std::sync::MutexGuard<'static, ()> {
        static TURN: Mutex<()> = Mutex::new(());
        let guard = TURN.lock().unwrap_or_else(|poison| poison.into_inner());
        reset();
        guard
    }

    #[test]
    fn a_repeat_is_folded_and_the_list_is_bounded() {
        let _turn = turn();
        let mut store = Store::default();
        push_event(&mut store, 0, Part::Pkarr, Level::Info, "a".into(), None);
        push_event(
            &mut store,
            1_000,
            Part::Pkarr,
            Level::Info,
            "a".into(),
            None,
        );
        assert_eq!(store.events.len(), 1);
        assert_eq!(store.events[0].repeats, 1);
        push_event(
            &mut store,
            2 * FOLD_MS,
            Part::Pkarr,
            Level::Info,
            "a".into(),
            None,
        );
        assert_eq!(store.events.len(), 2, "too late to fold");
        push_event(
            &mut store,
            2 * FOLD_MS,
            Part::Pkarr,
            Level::Info,
            "a".into(),
            Some("h".into()),
        );
        assert_eq!(store.events.len(), 3, "another host is another event");
        for i in 0..KEEP + 10 {
            push_event(
                &mut store,
                0,
                Part::Relay,
                Level::Info,
                format!("e{i}"),
                None,
            );
        }
        assert_eq!(store.events.len(), KEEP);
        assert_eq!(store.events.back().unwrap().text, format!("e{}", KEEP + 9));
    }

    #[test]
    fn the_status_follows_publishes_relays_and_hosts() {
        let _turn = turn();
        set_pkarr_relays(vec![("https://h/api/public/pkarr".into(), "host", None)]);
        pkarr_publish_failed("timeout");
        let view = snapshot();
        assert!(view["pkarr"]["publish"]["failing_since_ms"].is_i64());
        pkarr_published(r#"{"a":["1.2.3.4:5"]}"#, Some("https://h/api/public/pkarr"));
        let view = snapshot();
        assert!(view["pkarr"]["publish"]["failing_since_ms"].is_null());
        assert_eq!(view["pkarr"]["published_via"], "https://h/api/public/pkarr");
        assert_eq!(view["pkarr"]["record"]["a"][0], "1.2.3.4:5");
        assert_eq!(view["pkarr"]["relays"][0]["source"], "host");
        assert!(view["pkarr"]["relays"][0]["last_ok_ms"].is_i64());
        assert!(events().iter().any(|e| e.text == "record published again"));

        set_relays(vec!["https://relay/".into()], true);
        set_relays(vec![], true);
        let view = snapshot();
        assert!(view["relay"]["no_relay_since_ms"].is_i64());
        assert!(events()
            .iter()
            .any(|e| e.text == "relay connection lost"
                && e.host.as_deref() == Some("https://relay/")));
        set_relays(vec![], false);
        assert!(
            snapshot()["relay"]["no_relay_since_ms"].is_null(),
            "no relay wanted, none missed"
        );

        directory_synced("pk:host", Some("1.2.3.4:60321".into()), true, 3);
        directory_pushed("pk:host", None, false);
        let view = snapshot();
        assert_eq!(view["directory"]["hosts"]["pk:host"]["records_taken"], 3);
        assert_eq!(
            view["directory"]["hosts"]["pk:host"]["address"],
            "1.2.3.4:60321"
        );
        assert!(view["directory"]["hosts"]["pk:host"]["push"]["failing_since_ms"].is_i64());
        let lines = lines();
        assert!(lines
            .iter()
            .any(|l| l["source"] == "directory"
                && l["text"].as_str().unwrap().ends_with("- pk:host")));
    }

    #[test]
    fn a_failure_becomes_an_alert_only_once_it_lasts() {
        let _turn = turn();
        pkarr_publish_failed("no route");
        let now = now_ms();
        assert!(lasting_failures(now).is_empty());
        let later = lasting_failures(now + PKARR_ALERT_MS + 1_000);
        assert_eq!(later.len(), 1);
        assert_eq!(later[0].kind, "discovery.pkarr");
        assert!(later[0].summary.contains("no route"));

        directory_synced("pk:a", None, false, 0);
        let directory = |at: i64| {
            lasting_failures(at)
                .iter()
                .any(|f| f.kind == "discovery.directory")
        };
        assert!(
            !directory(now_ms() + 60_000),
            "one failed sync is no alert yet"
        );
        assert!(directory(now_ms() + DIRECTORY_ALERT_MS + 1_000));
        directory_synced("pk:b", None, true, 0);
        assert!(!directory(now_ms() + DIRECTORY_ALERT_MS + 1_000));

        set_relays(vec![], true);
        assert!(lasting_failures(now_ms() + RELAY_ALERT_MS + 1_000)
            .iter()
            .any(|f| f.kind == "discovery.relay"));
    }
}
