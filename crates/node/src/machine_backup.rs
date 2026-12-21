//! A machine backup: what makes this machine itself and the principal of its
//! own network, sealed under a passphrase (spec
//! `docs/superpowers/specs/2026-12-20-network-key-identity-design.md`, 4.4).
//!
//! The file is one JSON document, `<slug>-machine-backup.json`:
//! `{version: 1, kdf: {alg: "argon2id", m, t, p, salt}, nonce, ciphertext}`.
//! The payload is JSON sealed with XChaCha20-Poly1305 under a key Argon2id
//! derives from the passphrase; the header (version and kdf) is the AEAD's
//! associated data, so it cannot be swapped. The passphrase is never stored
//! or logged. The payload holds the node key, the own network's authority
//! (key, roster, card), its shared database, the connection key, the
//! machine's name and the network settings - no models, API keys, provider
//! secrets, conversations or remote memberships.

use anyhow::{bail, Context, Result};
use base64::Engine as _;
use chacha20poly1305::{
    aead::{Aead, AeadCore, KeyInit, OsRng, Payload},
    XChaCha20Poly1305, XNonce,
};
use ed25519_dalek::SigningKey;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::network_authority::AuthorityDocument;

pub(crate) const VERSION: u32 = 1;
pub(crate) const MIN_PASSPHRASE_CHARS: usize = 12;
const KDF_ALG: &str = "argon2id";
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;

/// Argon2id costs. The defaults take about a second on a desktop; a file
/// naming more than the caps is refused unopened, so a forged header cannot
/// make the node spend gigabytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct KdfCost {
    /// Memory in KiB.
    pub(crate) m: u32,
    pub(crate) t: u32,
    pub(crate) p: u32,
}

impl KdfCost {
    pub(crate) const DEFAULT: Self = Self { m: 64 * 1024, t: 3, p: 1 };
    const MAX_M: u32 = 1024 * 1024;
    const MAX_T: u32 = 16;
    const MAX_P: u32 = 8;

    fn within_caps(&self) -> bool {
        self.m >= 8 && self.m <= Self::MAX_M && (1..=Self::MAX_T).contains(&self.t) && (1..=Self::MAX_P).contains(&self.p)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Kdf {
    pub(crate) alg: String,
    pub(crate) m: u32,
    pub(crate) t: u32,
    pub(crate) p: u32,
    /// Base64.
    pub(crate) salt: String,
}

/// The file as written to disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct SealedBackup {
    pub(crate) version: u32,
    pub(crate) kdf: Kdf,
    /// Base64.
    pub(crate) nonce: String,
    /// Base64.
    pub(crate) ciphertext: String,
}

/// What the backup restores.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct BackupPayload {
    /// The node key's 32-byte seed, hex - the content of `.pom-node.key`.
    pub(crate) node_key: String,
    /// The own network's authority: its key, roster and card.
    pub(crate) authority: AuthorityDocument,
    /// The own network's shared database file, base64.
    pub(crate) network_db: String,
    pub(crate) connection_key: String,
    pub(crate) machine_name: Option<String>,
    pub(crate) network: crate::config::NetworkSettings,
    /// When the backup was made, Unix seconds.
    pub(crate) made_at: i64,
}

/// A passphrase that is wrong, or a file that is damaged: the two are not
/// told apart, on purpose.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Unreadable;

pub(crate) fn passphrase_is_long_enough(passphrase: &str) -> bool {
    passphrase.chars().count() >= MIN_PASSPHRASE_CHARS
}

pub(crate) fn file_name() -> String {
    format!("{}-machine-backup.json", crate::brand::slug())
}

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

fn derive_key(passphrase: &str, salt: &[u8], cost: KdfCost) -> Result<[u8; 32]> {
    let params = argon2::Params::new(cost.m, cost.t, cost.p, Some(32))
        .map_err(|error| anyhow::anyhow!("invalid key derivation cost: {error}"))?;
    let argon = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut key = [0u8; 32];
    argon
        .hash_password_into(passphrase.as_bytes(), salt, &mut key)
        .map_err(|error| anyhow::anyhow!("key derivation failed: {error}"))?;
    Ok(key)
}

/// The header bytes bound to the ciphertext.
fn associated_data(version: u32, kdf: &Kdf) -> Vec<u8> {
    serde_json::to_vec(&(version, kdf)).expect("canonical JSON")
}

pub(crate) fn seal(payload: &BackupPayload, passphrase: &str, cost: KdfCost) -> Result<SealedBackup> {
    if !passphrase_is_long_enough(passphrase) {
        bail!("the passphrase needs at least {MIN_PASSPHRASE_CHARS} characters");
    }
    let mut salt = [0u8; SALT_LEN];
    OsRng.fill_bytes(&mut salt);
    let key = derive_key(passphrase, &salt, cost)?;
    let kdf = Kdf {
        alg: KDF_ALG.to_string(),
        m: cost.m,
        t: cost.t,
        p: cost.p,
        salt: b64().encode(salt),
    };
    let cipher = XChaCha20Poly1305::new(&key.into());
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
    let plain = serde_json::to_vec(payload)?;
    let aad = associated_data(VERSION, &kdf);
    let ciphertext = cipher
        .encrypt(&nonce, Payload { msg: &plain, aad: &aad })
        .map_err(|_| anyhow::anyhow!("could not seal the backup"))?;
    Ok(SealedBackup {
        version: VERSION,
        kdf,
        nonce: b64().encode(nonce),
        ciphertext: b64().encode(ciphertext),
    })
}

pub(crate) fn open(sealed: &SealedBackup, passphrase: &str) -> Result<BackupPayload, Unreadable> {
    if sealed.version != VERSION || sealed.kdf.alg != KDF_ALG {
        return Err(Unreadable);
    }
    let cost = KdfCost {
        m: sealed.kdf.m,
        t: sealed.kdf.t,
        p: sealed.kdf.p,
    };
    if !cost.within_caps() {
        return Err(Unreadable);
    }
    let salt = b64().decode(&sealed.kdf.salt).map_err(|_| Unreadable)?;
    let nonce = b64().decode(&sealed.nonce).map_err(|_| Unreadable)?;
    let ciphertext = b64().decode(&sealed.ciphertext).map_err(|_| Unreadable)?;
    if nonce.len() != NONCE_LEN || salt.len() < 8 {
        return Err(Unreadable);
    }
    let key = derive_key(passphrase, &salt, cost).map_err(|_| Unreadable)?;
    let cipher = XChaCha20Poly1305::new(&key.into());
    let aad = associated_data(sealed.version, &sealed.kdf);
    let plain = cipher
        .decrypt(XNonce::from_slice(&nonce), Payload { msg: &ciphertext, aad: &aad })
        .map_err(|_| Unreadable)?;
    serde_json::from_slice(&plain).map_err(|_| Unreadable)
}

/// The node key a payload carries, refused unless the authority is that
/// key's own network (a backup restores a principal, never a member).
pub(crate) fn signing_key_of(payload: &BackupPayload) -> Result<SigningKey> {
    let bytes = hex::decode(payload.node_key.trim()).context("the node key is not hex")?;
    let seed = <[u8; 32]>::try_from(bytes.as_slice())
        .map_err(|_| anyhow::anyhow!("the node key is not 32 bytes"))?;
    let signing_key = SigningKey::from_bytes(&seed);
    if crate::network_authority::NetworkKey::of_signing_key(&signing_key) != payload.authority.key {
        bail!("the backup's network is not its machine's own");
    }
    payload.authority.validate()?;
    Ok(signing_key)
}

/// Where a restore writes.
pub(crate) struct RestoreTargets {
    pub(crate) node_key: PathBuf,
    pub(crate) authority: PathBuf,
    /// The folder the network databases live in (`config::network_db_path`).
    pub(crate) network_db: PathBuf,
}

impl RestoreTargets {
    pub(crate) fn live() -> Self {
        let net = crate::memberships::NetworkId(String::new());
        let db = crate::config::network_db_path(&net);
        Self {
            node_key: crate::identity::key_path(),
            authority: crate::config::authority_path(),
            network_db: db.parent().map(Path::to_path_buf).unwrap_or_default(),
        }
    }

    fn network_db_file(&self, net: &crate::memberships::NetworkId) -> PathBuf {
        let name = crate::config::network_db_path(net)
            .file_name()
            .map(|name| name.to_os_string())
            .unwrap_or_default();
        self.network_db.join(name)
    }
}

/// Writes what a backup holds: the network database, the authority with a
/// card one `seq` past the backup's (so members prefer the restored copy) and
/// last the node key, which is what makes the next start this machine.
/// Answers the restored authority.
pub(crate) fn write_restored(payload: &BackupPayload, targets: &RestoreTargets, now: i64) -> Result<AuthorityDocument> {
    let signing_key = signing_key_of(payload)?;
    let net = payload.authority.net();
    let db_bytes = b64()
        .decode(&payload.network_db)
        .context("the network database is not base64")?;

    let db_path = targets.network_db_file(&net);
    for suffix in ["", "-wal", "-shm"] {
        let mut path = db_path.clone().into_os_string();
        path.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(path));
    }
    write_private(&db_path, &db_bytes)?;

    let mut document = payload.authority.clone();
    if let Some(card) = document.card.clone() {
        document.card = Some(crate::network_authority::sign_card(
            &signing_key,
            card.seq + 1,
            card.fields(),
            now,
        )?);
    }
    crate::network_authority::persist_json(
        // The document has the file's `{key, roster, card}` shape.
        &document,
        Some(&targets.authority),
        true,
    )?;
    write_private(&targets.node_key, hex::encode(signing_key.to_bytes()).as_bytes())?;
    Ok(document)
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temp = path.with_extension(format!("restore-{}", uuid::Uuid::new_v4().simple()));
    std::fs::write(&temp, bytes).with_context(|| format!("could not write {}", temp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&temp, path).with_context(|| format!("could not install {}", path.display()))
}

#[cfg(test)]
mod tests;
