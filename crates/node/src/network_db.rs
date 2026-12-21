//! What the admins of one network share, in one SQLite file per network and
//! per admin, synced by the node itself (network key identity spec, 4.6).
//!
//! Every row is signed by the admin that wrote it, so any admin can relay a
//! row it did not write. A receiver checks the signature, that the author is
//! an admin of the newest roster and that it may write that table
//! ([`may_write`]): the admission list is any admin's, everything else the
//! principal's. The newer `updated_at` wins, the author key breaking ties;
//! a row from the future past `CLOCK_LEEWAY_SECS` is refused.
//!
//! Data one admin observes (`last_seen_at`) stays in a local table, never
//! synced.

use crate::network_authority::AuthorityPrincipal;
use crate::memberships::NetworkId;
use crate::network_authority::{sign_bytes, verify_bytes, AuthorityDocument};
use anyhow::{bail, Context, Result};
use ed25519_dalek::SigningKey;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::{Arc, Mutex};

const ROW_LABEL: &[u8] = b"pom-network-row/v1\n";

/// The admission list: one row per member, keyed by node id.
pub(crate) const ADMISSIONS: &str = "admissions";
/// The signed `AdminRoster` (key `""`).
pub(crate) const ROSTER: &str = "roster";
/// The signed `NetworkCard` (key `""`).
pub(crate) const CARD: &str = "card";
/// The full `NetworkSettings` (key `""`).
pub(crate) const SETTINGS: &str = "settings";
/// The model -> projector / MTP draft links, keyed by model and kind.
pub(crate) const SIDECAR_LINKS: &str = "sidecar_links";

const TABLES: [&str; 5] = [ADMISSIONS, ROSTER, CARD, SETTINGS, SIDECAR_LINKS];

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Who may write a table: the admission list is any admin's decision, the
/// rest only the principal's.
pub(crate) fn may_write(table: &str, author: &AuthorityPrincipal, document: &AuthorityDocument) -> bool {
    if !TABLES.contains(&table) {
        return false;
    }
    if author.pubkey == document.key.0 {
        return true;
    }
    table == ADMISSIONS && crate::network_authority::control_issuer_is_admin(document, author)
}

/// One signed row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SharedRow {
    pub(crate) table: String,
    pub(crate) key: String,
    /// The value as JSON text, signed as it is.
    pub(crate) value: String,
    /// Unix milliseconds, the writer's clock.
    pub(crate) updated_at: i64,
    pub(crate) author: AuthorityPrincipal,
    pub(crate) signature: String,
}

impl SharedRow {
    fn message(&self, net: &NetworkId) -> Vec<u8> {
        let mut bytes = ROW_LABEL.to_vec();
        bytes.extend(
            serde_json::to_vec(&(net, &self.table, &self.key, &self.value, self.updated_at))
                .expect("canonical JSON"),
        );
        bytes
    }

    /// The order two versions of one row are settled by.
    fn rank(&self) -> (i64, &str) {
        (self.updated_at, self.author.pubkey.as_str())
    }

    pub(crate) fn parse<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_str(&self.value)
            .with_context(|| format!("unreadable {} row {}", self.table, self.key))
    }
}

/// Signs `value` as `author` for `net`.
pub(crate) fn sign_row(
    signing_key: &SigningKey,
    author: &AuthorityPrincipal,
    net: &NetworkId,
    table: &str,
    key: &str,
    value: String,
    updated_at: i64,
) -> Result<SharedRow> {
    if author.pubkey != hex::encode(signing_key.verifying_key().as_bytes()) {
        bail!("the signing key is not the author's");
    }
    let mut row = SharedRow {
        table: table.to_string(),
        key: key.to_string(),
        value,
        updated_at,
        author: author.clone(),
        signature: String::new(),
    };
    row.signature = sign_bytes(signing_key, &row.message(net));
    Ok(row)
}

/// Whether `row` may be taken now: signed by its author, written by someone
/// allowed to write its table, valid JSON, and not from the future.
pub(crate) fn verify_row(row: &SharedRow, document: &AuthorityDocument, now_ms: i64) -> Result<()> {
    if row.updated_at > now_ms + crate::membership::CLOCK_LEEWAY_SECS * 1000 {
        bail!("the row was written in the future");
    }
    if !may_write(&row.table, &row.author, document) {
        bail!("{} may not write {}", row.author.node_id, row.table);
    }
    serde_json::from_str::<serde_json::Value>(&row.value).context("the row is not JSON")?;
    verify_bytes(&row.author.pubkey, &row.message(&document.net()), &row.signature)
}

/// One row's version, for the exchange.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RowVersion {
    pub(crate) table: String,
    pub(crate) key: String,
    pub(crate) updated_at: i64,
    pub(crate) author_key: String,
}

impl RowVersion {
    fn rank(&self) -> (i64, &str) {
        (self.updated_at, self.author_key.as_str())
    }
}

/// One network's shared database on this admin.
#[derive(Clone)]
pub(crate) struct NetworkDb {
    connection: Arc<Mutex<Connection>>,
    net: NetworkId,
}

impl NetworkDb {
    pub(crate) fn open(path: &Path, net: NetworkId) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let connection = Connection::open(path)
            .with_context(|| format!("could not open {}", path.display()))?;
        connection.busy_timeout(std::time::Duration::from_secs(5))?;
        connection.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        Self::with(connection, net)
    }

    /// Whether the shared database at `path` approves any member, without
    /// keeping it open: what the startup reads before the network runs.
    pub(crate) fn approves_members_at(path: &Path, net: NetworkId) -> bool {
        path.exists()
            && Self::open(path, net)
                .and_then(|db| db.admissions())
                .is_ok_and(|records| {
                    records
                        .iter()
                        .any(|record| record.status == crate::network_lobby::AdmissionStatus::Approved)
                })
    }

    #[cfg(test)]
    pub(crate) fn in_memory(net: NetworkId) -> Result<Self> {
        Self::with(Connection::open_in_memory()?, net)
    }

    fn with(connection: Connection, net: NetworkId) -> Result<Self> {
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS rows (
                tbl TEXT NOT NULL,
                key TEXT NOT NULL,
                value TEXT NOT NULL,
                updated_at INTEGER NOT NULL,
                author TEXT NOT NULL,
                signature TEXT NOT NULL,
                PRIMARY KEY (tbl, key)
            );
            CREATE TABLE IF NOT EXISTS local_seen (
                node_id TEXT PRIMARY KEY,
                at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS meta (
                name TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );",
        )?;
        let stored: Option<String> = connection
            .query_row("SELECT value FROM meta WHERE name = 'net'", [], |row| row.get(0))
            .optional()?;
        match stored {
            Some(stored) if stored != net.0 => {
                bail!("the database belongs to another network")
            }
            Some(_) => {}
            None => {
                connection.execute(
                    "INSERT INTO meta (name, value) VALUES ('net', ?1)",
                    params![net.0],
                )?;
            }
        }
        Ok(Self {
            connection: Arc::new(Mutex::new(connection)),
            net,
        })
    }

    pub(crate) fn net(&self) -> &NetworkId {
        &self.net
    }

    /// A consistent copy of the whole file, taken through SQLite itself
    /// (`VACUUM INTO`), so rows still in the write-ahead log are in it: what
    /// a machine backup carries (`machine_backup.rs`).
    pub(crate) fn snapshot(&self) -> Result<Vec<u8>> {
        let copy = std::env::temp_dir().join(format!(
            "{}-network-copy-{}.db",
            crate::brand::slug(),
            uuid::Uuid::new_v4().simple()
        ));
        let taken = self
            .lock()
            .execute("VACUUM INTO ?1", params![copy.to_string_lossy()])
            .context("could not copy the network database")
            .and_then(|_| std::fs::read(&copy).context("could not read the network database copy"));
        let _ = std::fs::remove_file(&copy);
        taken
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.connection.lock().expect("network db lock")
    }

    pub(crate) fn get(&self, table: &str, key: &str) -> Result<Option<SharedRow>> {
        self.lock()
            .query_row(
                "SELECT tbl, key, value, updated_at, author, signature FROM rows
                 WHERE tbl = ?1 AND key = ?2",
                params![table, key],
                read_row,
            )
            .optional()?
            .transpose()
    }

    pub(crate) fn table(&self, table: &str) -> Result<Vec<SharedRow>> {
        let connection = self.lock();
        let mut statement = connection.prepare(
            "SELECT tbl, key, value, updated_at, author, signature FROM rows
             WHERE tbl = ?1 ORDER BY key",
        )?;
        let rows = statement.query_map(params![table], read_row)?;
        rows.map(|row| row?).collect()
    }

    pub(crate) fn rows(&self) -> Result<Vec<SharedRow>> {
        let connection = self.lock();
        let mut statement = connection.prepare(
            "SELECT tbl, key, value, updated_at, author, signature FROM rows ORDER BY tbl, key",
        )?;
        let rows = statement.query_map([], read_row)?;
        rows.map(|row| row?).collect()
    }

    fn store(connection: &Connection, row: &SharedRow) -> Result<()> {
        connection.execute(
            "INSERT INTO rows (tbl, key, value, updated_at, author, signature)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (tbl, key) DO UPDATE SET value = ?3, updated_at = ?4,
                author = ?5, signature = ?6",
            params![
                row.table,
                row.key,
                row.value,
                row.updated_at,
                serde_json::to_string(&row.author)?,
                row.signature,
            ],
        )?;
        Ok(())
    }

    /// Writes `value` as this admin. The row's time is never older than the
    /// one it replaces, so a later write always wins locally, whatever the
    /// clock did.
    pub(crate) fn write<T: Serialize>(
        &self,
        signing_key: &SigningKey,
        author: &AuthorityPrincipal,
        document: &AuthorityDocument,
        table: &str,
        key: &str,
        value: &T,
    ) -> Result<SharedRow> {
        if document.net() != self.net {
            bail!("the database belongs to another network");
        }
        if !may_write(table, author, document) {
            bail!("this admin may not write {table}");
        }
        let connection = self.lock();
        let previous: Option<i64> = connection
            .query_row(
                "SELECT updated_at FROM rows WHERE tbl = ?1 AND key = ?2",
                params![table, key],
                |row| row.get(0),
            )
            .optional()?;
        let updated_at = previous.map_or(now_ms(), |previous| now_ms().max(previous + 1));
        let row = sign_row(
            signing_key,
            author,
            &self.net,
            table,
            key,
            serde_json::to_string(value)?,
            updated_at,
        )?;
        Self::store(&connection, &row)?;
        Ok(row)
    }

    /// Takes the rows that verify and are newer than what this database
    /// holds; answers the ones taken.
    pub(crate) fn merge(&self, rows: Vec<SharedRow>, document: &AuthorityDocument) -> Result<Vec<SharedRow>> {
        if document.net() != self.net {
            bail!("the rows belong to another network");
        }
        let now = now_ms();
        let connection = self.lock();
        let mut taken = Vec::new();
        for row in rows {
            if let Err(error) = verify_row(&row, document, now) {
                tracing::debug!("network row refused: {error:#}");
                continue;
            }
            let current = connection
                .query_row(
                    "SELECT tbl, key, value, updated_at, author, signature FROM rows
                     WHERE tbl = ?1 AND key = ?2",
                    params![row.table, row.key],
                    read_row,
                )
                .optional()?
                .transpose()?;
            if current.as_ref().is_some_and(|current| current.rank() >= row.rank()) {
                continue;
            }
            Self::store(&connection, &row)?;
            taken.push(row);
        }
        Ok(taken)
    }

    pub(crate) fn versions(&self) -> Result<Vec<RowVersion>> {
        Ok(self
            .rows()?
            .into_iter()
            .map(|row| RowVersion {
                table: row.table,
                key: row.key,
                updated_at: row.updated_at,
                author_key: row.author.pubkey,
            })
            .collect())
    }

    /// One hash over every row's version: two admins whose digests match
    /// hold the same rows.
    pub(crate) fn digest(&self) -> Result<String> {
        let mut hasher = Sha256::new();
        for version in self.versions()? {
            hasher.update(
                serde_json::to_vec(&(
                    &version.table,
                    &version.key,
                    version.updated_at,
                    &version.author_key,
                ))
                .expect("canonical JSON"),
            );
            hasher.update(b"\n");
        }
        Ok(hex::encode(hasher.finalize()))
    }

    /// The rows this database holds newer than `theirs` says, or that
    /// `theirs` lacks: what to send to whoever sent `theirs`.
    pub(crate) fn newer_than(&self, theirs: &[RowVersion]) -> Result<Vec<SharedRow>> {
        Ok(self
            .rows()?
            .into_iter()
            .filter(|row| {
                !theirs.iter().any(|version| {
                    version.table == row.table && version.key == row.key && version.rank() >= row.rank()
                })
            })
            .collect())
    }

    /// The rows `theirs` holds newer than this database, or that it lacks:
    /// what to ask whoever sent `theirs` for.
    pub(crate) fn wanted_from(&self, theirs: &[RowVersion]) -> Result<Vec<RowVersion>> {
        let ours = self.versions()?;
        Ok(theirs
            .iter()
            .filter(|version| {
                !ours.iter().any(|own| {
                    own.table == version.table && own.key == version.key && own.rank() >= version.rank()
                })
            })
            .cloned()
            .collect())
    }

    /// The rows named by `versions`, as this database holds them.
    pub(crate) fn rows_for(&self, versions: &[RowVersion]) -> Result<Vec<SharedRow>> {
        let mut rows = Vec::new();
        for version in versions {
            if let Some(row) = self.get(&version.table, &version.key)? {
                rows.push(row);
            }
        }
        Ok(rows)
    }

    /// Notes when this admin last saw `node_id` live. Local only.
    pub(crate) fn note_seen(&self, node_id: &str, at: i64) -> Result<()> {
        self.lock().execute(
            "INSERT INTO local_seen (node_id, at) VALUES (?1, ?2)
             ON CONFLICT (node_id) DO UPDATE SET at = MAX(at, ?2)",
            params![node_id, at],
        )?;
        Ok(())
    }

    pub(crate) fn seen(&self, node_id: &str) -> Result<Option<i64>> {
        Ok(self
            .lock()
            .query_row(
                "SELECT at FROM local_seen WHERE node_id = ?1",
                params![node_id],
                |row| row.get(0),
            )
            .optional()?)
    }
}

/// Typed access over the rows. Each setter signs as the local admin.
impl NetworkDb {
    /// The admission list, with each record's `last_seen_at` from this
    /// admin's own sightings.
    pub(crate) fn admissions(&self) -> Result<Vec<crate::network_lobby::AdmissionRecord>> {
        let mut records = Vec::new();
        for row in self.table(ADMISSIONS)?.into_iter().filter(|row| row.value != "null") {
            let mut record: crate::network_lobby::AdmissionRecord = row.parse()?;
            record.last_seen_at = self.seen(&record.node_id)?;
            records.push(record);
        }
        Ok(records)
    }

    #[cfg(test)]
    pub(crate) fn admission(&self, node_id: &str) -> Result<Option<crate::network_lobby::AdmissionRecord>> {
        let Some(row) = self.get(ADMISSIONS, node_id)?.filter(|row| row.value != "null") else {
            return Ok(None);
        };
        let mut record: crate::network_lobby::AdmissionRecord = row.parse()?;
        record.last_seen_at = self.seen(node_id)?;
        Ok(Some(record))
    }

    #[cfg(test)]
    /// Writes one member's record. `last_seen_at` is kept locally, not
    /// signed into the row.
    pub(crate) fn set_admission(
        &self,
        signing_key: &SigningKey,
        author: &AuthorityPrincipal,
        document: &AuthorityDocument,
        record: &crate::network_lobby::AdmissionRecord,
    ) -> Result<SharedRow> {
        if let Some(at) = record.last_seen_at {
            self.note_seen(&record.node_id, at)?;
        }
        let mut shared = record.clone();
        shared.last_seen_at = None;
        self.write(signing_key, author, document, ADMISSIONS, &record.node_id, &shared)
    }



    pub(crate) fn sidecar_links(&self) -> Result<Vec<crate::catalog::SidecarLink>> {
        self.table(SIDECAR_LINKS)?
            .iter()
            .filter(|row| row.value != "null")
            .map(SharedRow::parse)
            .collect()
    }

    /// Replaces the whole link list: rows for links no longer there are
    /// written as `null`, so the removal syncs like any write.
    pub(crate) fn set_sidecar_links(
        &self,
        signing_key: &SigningKey,
        author: &AuthorityPrincipal,
        document: &AuthorityDocument,
        links: &[crate::catalog::SidecarLink],
    ) -> Result<Vec<SharedRow>> {
        let key_of = |link: &crate::catalog::SidecarLink| {
            format!("{}\n{}", link.model_key, serde_json::to_string(&link.kind).unwrap_or_default())
        };
        let mut written = Vec::new();
        for row in self.table(SIDECAR_LINKS)? {
            if row.value != "null" && !links.iter().any(|link| key_of(link) == row.key) {
                written.push(self.write(signing_key, author, document, SIDECAR_LINKS, &row.key, &serde_json::Value::Null)?);
            }
        }
        for link in links {
            let key = key_of(link);
            if self.get(SIDECAR_LINKS, &key)?.is_some_and(|row| row.parse::<crate::catalog::SidecarLink>().ok().as_ref() == Some(link)) {
                continue;
            }
            written.push(self.write(signing_key, author, document, SIDECAR_LINKS, &key, link)?);
        }
        Ok(written)
    }
}

/// One network's shared database as this admin writes it: the database, the
/// network's live authority (the roster a write is checked against), this
/// node's key, and the rows written here that still have to reach the other
/// admins (`take_outbox`, drained every second by `webui::network_sync`).
pub(crate) struct SharedStore {
    db: NetworkDb,
    authority: crate::network_authority::NetworkAuthority,
    signing_key: Arc<SigningKey>,
    me: AuthorityPrincipal,
    outbox: Mutex<Vec<SharedRow>>,
}

impl SharedStore {
    pub(crate) fn new(
        db: NetworkDb,
        authority: crate::network_authority::NetworkAuthority,
        signing_key: Arc<SigningKey>,
        me: AuthorityPrincipal,
    ) -> Self {
        Self {
            db,
            authority,
            signing_key,
            me,
            outbox: Mutex::new(Vec::new()),
        }
    }

    pub(crate) fn db(&self) -> &NetworkDb {
        &self.db
    }

    fn queue(&self, rows: Vec<SharedRow>) {
        if rows.is_empty() {
            return;
        }
        self.outbox.lock().expect("outbox lock").extend(rows);
    }

    /// The rows written here since the last call.
    pub(crate) fn take_outbox(&self) -> Vec<SharedRow> {
        std::mem::take(&mut *self.outbox.lock().expect("outbox lock"))
    }

    /// Writes `value` signed as this admin and queues it for the others.
    pub(crate) fn write<T: Serialize>(&self, table: &str, key: &str, value: &T) -> Result<SharedRow> {
        let row = self.db.write(
            &self.signing_key,
            &self.me,
            &self.authority.document(),
            table,
            key,
            value,
        )?;
        self.queue(vec![row.clone()]);
        Ok(row)
    }

    /// Signs again as this admin every row `author_key` wrote (the roster and
    /// card aside): what the principal does before demoting that admin, whose
    /// rows would no longer verify.
    pub(crate) fn adopt_rows_of(&self, author_key: &str) -> Result<usize> {
        let mut adopted = 0;
        for row in self.db.rows()? {
            if row.author.pubkey != author_key || row.table == ROSTER || row.table == CARD {
                continue;
            }
            let value: serde_json::Value = row.parse()?;
            self.write(&row.table, &row.key, &value)?;
            adopted += 1;
        }
        Ok(adopted)
    }

    /// Makes the database hold `records` as the admission list: writes
    /// each record whose shared part changed, and removes (a `null` row)
    /// each one no longer listed. `last_seen_at` is noted locally.
    pub(crate) fn store_admissions(&self, records: &[crate::network_lobby::AdmissionRecord]) -> Result<()> {
        let shared_part = |record: &crate::network_lobby::AdmissionRecord| {
            let mut record = record.clone();
            record.last_seen_at = None;
            record
        };
        let current = self.db.admissions()?;
        for record in records {
            if let Some(at) = record.last_seen_at {
                self.db.note_seen(&record.node_id, at)?;
            }
            let unchanged = current
                .iter()
                .find(|held| held.node_id == record.node_id)
                .is_some_and(|held| shared_part(held) == shared_part(record));
            if !unchanged {
                self.write(ADMISSIONS, &record.node_id, &shared_part(record))?;
            }
        }
        for held in &current {
            if !records.iter().any(|record| record.node_id == held.node_id) {
                self.write(ADMISSIONS, &held.node_id, &serde_json::Value::Null)?;
            }
        }
        Ok(())
    }

    /// Replaces the sidecar link list (the principal's).
    pub(crate) fn store_sidecar_links(&self, links: &[crate::catalog::SidecarLink]) -> Result<()> {
        let rows = self.db.set_sidecar_links(
            &self.signing_key,
            &self.me,
            &self.authority.document(),
            links,
        )?;
        self.queue(rows);
        Ok(())
    }

    /// On the principal: writes its roster and card where the database
    /// holds older ones. Elsewhere does nothing.
    pub(crate) fn publish_principal_state(&self) -> Result<()> {
        let document = self.authority.document();
        if document.key.0 != self.me.pubkey {
            return Ok(());
        }
        let differs = |table: &str, value: &serde_json::Value| -> Result<bool> {
            Ok(self
                .db
                .get(table, "")?
                .and_then(|row| row.parse::<serde_json::Value>().ok())
                .is_none_or(|held| &held != value))
        };
        let roster = serde_json::to_value(&document.roster)?;
        if differs(ROSTER, &roster)? {
            self.write(ROSTER, "", &roster)?;
        }
        if let Some(card) = document.card.as_ref() {
            let card = serde_json::to_value(card)?;
            if differs(CARD, &card)? {
                self.write(CARD, "", &card)?;
            }
        }
        Ok(())
    }

    /// Takes the rows another admin sent that verify and are newer, and
    /// adopts a newer roster or card among them. Answers the rows taken.
    pub(crate) fn merge(&self, rows: Vec<SharedRow>) -> Result<Vec<SharedRow>> {
        // A roster row is checked against itself first: a newly promoted
        // admin's rows only verify against the roster that names it.
        for row in rows.iter().filter(|row| row.table == ROSTER || row.table == CARD) {
            let document = self.authority.document();
            if verify_row(row, &document, now_ms()).is_err() {
                continue;
            }
            let adopted = if row.table == ROSTER {
                row.parse().and_then(|roster| self.authority.adopt_roster(roster))
            } else {
                row.parse().and_then(|card| self.authority.adopt_card(card))
            };
            if let Err(error) = adopted {
                tracing::debug!("a shared {} row was not adopted: {error:#}", row.table);
            }
        }
        self.db.merge(rows, &self.authority.document())
    }
}

type RowResult = Result<SharedRow>;

fn read_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RowResult> {
    let author: String = row.get(4)?;
    Ok(serde_json::from_str::<AuthorityPrincipal>(&author)
        .context("unreadable row author")
        .and_then(|author| {
            Ok(SharedRow {
                table: row.get(0)?,
                key: row.get(1)?,
                value: row.get(2)?,
                updated_at: row.get(3)?,
                author,
                signature: row.get(5)?,
            })
        }))
}

#[cfg(test)]
#[path = "network_db_tests.rs"]
mod tests;
