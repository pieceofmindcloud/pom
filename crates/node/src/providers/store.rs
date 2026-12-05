//! Provider keys and the fallback model in `pom.db`, per owner (`""` is the
//! node, otherwise a business pack user id). Keys are sealed
//! (`crate::provider_secrets`); listings carry only the last four characters.

use super::catalog::{provider, PROVIDERS};
use crate::provider_secrets::ProviderSecrets;
use anyhow::{bail, Result};
use rusqlite::OptionalExtension;
use std::sync::Arc;

/// A provider as a listing shows it: never the key.
#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct ProviderEntry {
    pub code: String,
    pub name: String,
    pub keys_url: String,
    pub configured: bool,
    pub last4: Option<String>,
    /// A key is saved but does not open here (the node identity changed).
    pub needs_reentry: bool,
    pub updated_at: Option<String>,
}

pub(crate) struct ProviderStore {
    db: Arc<crate::db::PomDb>,
    secrets: ProviderSecrets,
}

impl ProviderStore {
    pub(crate) fn new(db: Arc<crate::db::PomDb>, secrets: ProviderSecrets) -> Self {
        Self { db, secrets }
    }

    /// Every provider of the catalog, with this owner's key state.
    pub(crate) fn list(&self, owner: &str) -> Result<Vec<ProviderEntry>> {
        let rows: Vec<(String, String, String, String)> =
            self.db.with_read("list provider keys", |c| {
                let mut statement = c.prepare(
                    "SELECT provider, sealed, last4, updated_at FROM provider_keys WHERE owner = ?1",
                )?;
                let rows = statement
                    .query_map([owner], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(rows)
            })?;
        Ok(PROVIDERS
            .iter()
            .map(|info| {
                let row = rows.iter().find(|(code, ..)| code == info.code);
                let opens = row
                    .map(|(code, sealed, ..)| self.secrets.open(owner, code, sealed).is_some())
                    .unwrap_or(false);
                ProviderEntry {
                    code: info.code.into(),
                    name: info.name.into(),
                    keys_url: info.keys_url.into(),
                    configured: opens,
                    last4: row.filter(|_| opens).map(|(_, _, last4, _)| last4.clone()),
                    needs_reentry: row.is_some() && !opens,
                    updated_at: row.map(|(.., at)| at.clone()),
                }
            })
            .collect())
    }

    /// This owner's key for the provider, when one is saved and opens.
    pub(crate) fn key(&self, owner: &str, code: &str) -> Option<String> {
        let sealed: Option<String> = self
            .db
            .with_read("read a provider key", |c| {
                Ok(c.query_row(
                    "SELECT sealed FROM provider_keys WHERE owner = ?1 AND provider = ?2",
                    [owner, code],
                    |r| r.get(0),
                )
                .optional()?)
            })
            .ok()
            .flatten();
        self.secrets.open(owner, code, &sealed?)
    }

    /// Seals and saves the key (trimmed); a known provider and a non-empty key only.
    pub(crate) fn save(&self, owner: &str, code: &str, key: &str) -> Result<()> {
        if provider(code).is_none() {
            bail!("unknown provider '{code}'");
        }
        let key = key.trim();
        if key.is_empty() {
            bail!("the API key is empty");
        }
        let sealed = self.secrets.seal(owner, code, key);
        let last4: String = key
            .chars()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let now = chrono::Utc::now().to_rfc3339();
        self.db.with_write("save a provider key", |c| {
            c.execute(
                "INSERT INTO provider_keys (owner, provider, sealed, last4, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(owner, provider) DO UPDATE SET sealed = excluded.sealed, last4 = excluded.last4, updated_at = excluded.updated_at",
                [owner, code, &sealed, &last4, &now],
            )?;
            Ok(())
        })
    }

    pub(crate) fn remove(&self, owner: &str, code: &str) -> Result<()> {
        self.db.with_write("remove a provider key", |c| {
            c.execute(
                "DELETE FROM provider_keys WHERE owner = ?1 AND provider = ?2",
                [owner, code],
            )?;
            Ok(())
        })
    }

    pub(crate) fn fallback(&self, owner: &str) -> Option<String> {
        self.db
            .with_read("read the fallback model", |c| {
                Ok(c.query_row(
                    "SELECT fallback_model FROM provider_settings WHERE owner = ?1",
                    [owner],
                    |r| r.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten())
            })
            .ok()
            .flatten()
    }

    pub(crate) fn set_fallback(&self, owner: &str, model: Option<&str>) -> Result<()> {
        self.db.with_write("save the fallback model", |c| {
            c.execute(
                "INSERT INTO provider_settings (owner, fallback_model) VALUES (?1, ?2)
                 ON CONFLICT(owner) DO UPDATE SET fallback_model = excluded.fallback_model",
                rusqlite::params![owner, model],
            )?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider_secrets::ProviderSecrets;
    use std::sync::Arc;

    fn database(dir: &tempfile::TempDir) -> Arc<crate::db::PomDb> {
        Arc::new(crate::db::PomDb::open(dir.path().join("pom.db")).unwrap())
    }

    fn store(db: &Arc<crate::db::PomDb>, seed: u8) -> ProviderStore {
        ProviderStore::new(db.clone(), ProviderSecrets::from_seed(&[seed; 32]))
    }

    fn entry<'a>(list: &'a [ProviderEntry], code: &str) -> &'a ProviderEntry {
        list.iter().find(|e| e.code == code).unwrap()
    }

    #[test]
    fn a_saved_key_is_sealed_in_the_database() {
        let dir = tempfile::tempdir().unwrap();
        let db = database(&dir);
        let store = store(&db, 1);
        store.save("", "openai", "sk-abcd1234").unwrap();
        let raw: String = db
            .with_read("raw", |c| {
                Ok(c.query_row("SELECT sealed FROM provider_keys", [], |r| r.get(0))?)
            })
            .unwrap();
        assert!(!raw.contains("sk-abcd1234"));
        assert_eq!(store.key("", "openai").as_deref(), Some("sk-abcd1234"));
        let list = store.list("").unwrap();
        assert_eq!(list.len(), 12);
        let openai = entry(&list, "openai");
        assert!(openai.configured && !openai.needs_reentry);
        assert_eq!(openai.last4.as_deref(), Some("1234"));
        assert!(!entry(&list, "xai").configured);
    }

    #[test]
    fn save_trims_the_key() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&database(&dir), 1);
        store.save("", "groq", " sk-x9\n").unwrap();
        assert_eq!(store.key("", "groq").as_deref(), Some("sk-x9"));
        assert!(
            store.save("", "groq", "  \n").is_err(),
            "an empty key is refused"
        );
    }

    #[test]
    fn owners_do_not_see_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&database(&dir), 1);
        store.save("u1", "openai", "sk-user").unwrap();
        assert_eq!(store.key("", "openai"), None);
        assert!(!entry(&store.list("").unwrap(), "openai").configured);
        assert_eq!(store.key("u1", "openai").as_deref(), Some("sk-user"));
    }

    #[test]
    fn a_key_from_another_identity_needs_reentry() {
        let dir = tempfile::tempdir().unwrap();
        let db = database(&dir);
        store(&db, 1).save("", "openai", "sk-abcd1234").unwrap();
        let other = store(&db, 2);
        assert_eq!(other.key("", "openai"), None);
        let openai = entry(&other.list("").unwrap(), "openai").clone();
        assert!(!openai.configured && openai.needs_reentry);
    }

    #[test]
    fn unknown_codes_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&database(&dir), 1);
        assert!(store.save("", "nope", "k").is_err());
    }

    #[test]
    fn removing_a_key_forgets_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&database(&dir), 1);
        store.save("", "openai", "k1").unwrap();
        store.remove("", "openai").unwrap();
        assert_eq!(store.key("", "openai"), None);
    }

    #[test]
    fn fallback_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&database(&dir), 1);
        assert_eq!(store.fallback(""), None);
        store.set_fallback("", Some("gpt-5@openai")).unwrap();
        assert_eq!(store.fallback("").as_deref(), Some("gpt-5@openai"));
        assert_eq!(store.fallback("u1"), None);
        store.set_fallback("", None).unwrap();
        assert_eq!(store.fallback(""), None);
    }
}
