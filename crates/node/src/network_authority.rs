//! What a network is and who governs it
//! (`docs/superpowers/specs/2026-12-20-network-key-identity-design.md`).
//!
//! A network is its principal's node key ([`NetworkKey`]); its id is the
//! fingerprint of that key ([`NetworkId::of_key`]). Two objects, both signed
//! by that key, say everything else:
//!
//! - [`AdminRoster`]: the admins besides the principal. Members only. It
//!   never expires; `seq` grows with every change and a node keeps the
//!   highest it has verified, so an older copy is refused.
//! - [`NetworkCard`]: what anyone may know about the network - its name,
//!   organization and the three questions (listing, admission, connections).
//!   It travels wherever the network is shown: the directory, the LAN, the
//!   lobby grant and a manual export.
//!
//! [`AuthorityDocument`] is one network's verified state at a moment; the
//! free functions (`is_admin_key`, `control_issuer_is_admin`, the control
//! envelope) read it. [`NetworkAuthority`] is the live, persisted state.


use crate::config::{Admission, Connections, NetworkListing, NetworkSettings};
pub(crate) use crate::memberships::NetworkId;
use crate::profile::NodeProfile;
use anyhow::{bail, Context, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

const ROSTER_LABEL: &[u8] = b"pom-admin-roster/v1\n";
const CARD_LABEL: &[u8] = b"pom-network-card/v1\n";
const CONTROL_LABEL: &[u8] = b"pom-control/v2\n";

/// The version of a control envelope signed under this module.
pub(crate) const CONTROL_VERSION: u32 = 2;

/// Validity of a control envelope, on either side of the receiver's clock.
pub(crate) const CONTROL_WINDOW_SECS: i64 = 5 * 60;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct AuthorityPrincipal {
    pub(crate) node_id: String,
    pub(crate) peer_id: String,
    pub(crate) pubkey: String,
}


/// Nonces and command ids already consumed by **this** node. It lives in a
/// local file next to the chain (`<chain>.replay.json`), never in the trust
/// document: the document is shared (download, local discovery, public
/// directory) and replaced wholesale by `reconcile`, while this ledger is the
/// state of a single node.
///
/// Control-envelope entries expire with the envelope's window; administrative
/// mutation entries (grant, demotion, transfer, infer admission) do not expire,
/// because those signed records carry no clock - and they are rare.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ReplayLedger {
    entries: Vec<ReplayEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ReplayEntry {
    nonce: String,
    command_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    offer_id: Option<String>,
    /// Unix seconds after which the entry can be forgotten; `None` for an
    /// administrative mutation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expires_at: Option<i64>,
}

/// Where a chain's replay ledger lives: next to it.
pub(crate) fn replay_path_for(trust_path: &Path) -> PathBuf {
    trust_path.with_extension("replay.json")
}

fn load_replay_ledger(trust_path: Option<&Path>) -> ReplayLedger {
    let Some(path) = trust_path.map(replay_path_for) else {
        return ReplayLedger::default();
    };
    match std::fs::read_to_string(&path) {
        Ok(content) => serde_json::from_str(&content).unwrap_or_else(|error| {
            tracing::warn!("unreadable replay ledger at {}: {error}", path.display());
            ReplayLedger::default()
        }),
        Err(_) => ReplayLedger::default(),
    }
}


impl AuthorityPrincipal {
    pub(crate) fn from_signing_key(
        node_id: impl Into<String>,
        peer_id: impl Into<String>,
        signing_key: &SigningKey,
    ) -> Self {
        Self {
            node_id: node_id.into(),
            peer_id: peer_id.into(),
            pubkey: hex::encode(signing_key.verifying_key().as_bytes()),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct RevocationLedger {
    entries: Vec<crate::membership::Revocation>,
}

/// Where a chain's revocations live: next to it.
pub(crate) fn revocations_path_for(trust_path: &Path) -> PathBuf {
    trust_path.with_extension("revocations.json")
}

fn load_revocations(trust_path: Option<&Path>) -> Arc<Mutex<RevocationLedger>> {
    let ledger = trust_path
        .map(revocations_path_for)
        .and_then(|path| {
            std::fs::read_to_string(&path)
                .ok()
                .map(|content| (path, content))
        })
        .map(|(path, content)| {
            serde_json::from_str(&content).unwrap_or_else(|error| {
                tracing::warn!("unreadable revocation list at {}: {error}", path.display());
                RevocationLedger::default()
            })
        })
        .unwrap_or_default();
    Arc::new(Mutex::new(ledger))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct VouchLedger {
    entries: Vec<crate::membership::Vouch>,
}

/// Where a chain's vouches live: beside it, like its revocations.
pub(crate) fn vouches_path_for(trust_path: &Path) -> PathBuf {
    trust_path.with_extension("vouches.json")
}

fn load_vouches(trust_path: Option<&Path>) -> Arc<Mutex<VouchLedger>> {
    let ledger = trust_path
        .map(vouches_path_for)
        .and_then(|path| {
            std::fs::read_to_string(&path)
                .ok()
                .map(|content| (path, content))
        })
        .map(|(path, content)| {
            serde_json::from_str(&content).unwrap_or_else(|error| {
                tracing::warn!("unreadable roster vouches at {}: {error}", path.display());
                VouchLedger::default()
            })
        })
        .unwrap_or_default();
    Arc::new(Mutex::new(ledger))
}



fn unix_now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// A network: its principal's Ed25519 public key, in hex.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct NetworkKey(pub(crate) String);

impl NetworkKey {
    pub(crate) fn of_signing_key(signing_key: &SigningKey) -> Self {
        Self(hex::encode(signing_key.verifying_key().as_bytes()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    fn verifying_key(&self) -> Result<VerifyingKey> {
        verifying_key(&self.0)
    }

    /// The principal this key is: its node id and transport id derive from
    /// it (`identity.rs`), so nothing else needs to be carried.
    pub(crate) fn principal(&self) -> Result<AuthorityPrincipal> {
        let key = self.verifying_key()?;
        Ok(AuthorityPrincipal {
            node_id: crate::identity::NodeId::from_pubkey(&key).0,
            peer_id: crate::identity::trust_peer_id(key.as_bytes()),
            pubkey: self.0.clone(),
        })
    }

    pub(crate) fn id(&self) -> NetworkId {
        NetworkId::of_key(self)
    }
}

impl NetworkId {
    /// The network whose principal holds `key`: the same value as the old
    /// anchor fingerprint, so a network that never changed principal keeps
    /// its id.
    pub(crate) fn of_key(key: &NetworkKey) -> Self {
        Self(hex::encode(Sha256::digest(key.0.as_bytes())))
    }
}

fn verifying_key(pubkey: &str) -> Result<VerifyingKey> {
    let raw: [u8; 32] = hex::decode(pubkey)
        .context("the key is not hexadecimal")?
        .as_slice()
        .try_into()
        .map_err(|_| anyhow::anyhow!("the key has an invalid size"))?;
    VerifyingKey::from_bytes(&raw).context("invalid key")
}

pub(crate) fn sign_bytes(signing_key: &SigningKey, bytes: &[u8]) -> String {
    hex::encode(signing_key.sign(bytes).to_bytes())
}

pub(crate) fn verify_bytes(pubkey: &str, bytes: &[u8], signature: &str) -> Result<()> {
    let key = verifying_key(pubkey)?;
    let signature = Signature::from_slice(&hex::decode(signature).context("invalid signature")?)
        .context("invalid signature")?;
    key.verify(bytes, &signature)
        .context("the signature does not match")
}

fn labelled<T: Serialize>(label: &[u8], fields: &T) -> Vec<u8> {
    let mut bytes = label.to_vec();
    bytes.extend(serde_json::to_vec(fields).expect("canonical JSON"));
    bytes
}

/// The admins besides the principal, signed by the network key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AdminRoster {
    pub(crate) net: NetworkId,
    pub(crate) seq: u64,
    pub(crate) issued_at: i64,
    pub(crate) admins: Vec<AuthorityPrincipal>,
    pub(crate) signature: String,
}

impl AdminRoster {
    /// No secondaries yet: `seq` 0, unsigned. Never sent anywhere.
    pub(crate) fn empty(net: NetworkId) -> Self {
        Self {
            net,
            seq: 0,
            issued_at: 0,
            admins: Vec::new(),
            signature: String::new(),
        }
    }

    fn message(&self) -> Vec<u8> {
        labelled(ROSTER_LABEL, &(&self.net, self.seq, self.issued_at, &self.admins))
    }
}

pub(crate) fn sign_roster(
    signing_key: &SigningKey,
    seq: u64,
    admins: Vec<AuthorityPrincipal>,
    now: i64,
) -> Result<AdminRoster> {
    let key = NetworkKey::of_signing_key(signing_key);
    let mut roster = AdminRoster {
        net: key.id(),
        seq,
        issued_at: now,
        admins,
        signature: String::new(),
    };
    roster.signature = sign_bytes(signing_key, &roster.message());
    verify_roster(&roster, &key)?;
    Ok(roster)
}

/// Whether `roster` is `key`'s: its network, its signature, no principal
/// among the admins and no admin twice. The empty roster (`seq` 0) holds unsigned.
pub(crate) fn verify_roster(roster: &AdminRoster, key: &NetworkKey) -> Result<()> {
    if roster.net != key.id() {
        bail!("the admin list belongs to another network");
    }
    let principal = key.principal()?;
    for (index, admin) in roster.admins.iter().enumerate() {
        if admin.pubkey == principal.pubkey || admin.node_id == principal.node_id {
            bail!("the principal is not listed among the admins");
        }
        if roster.admins[..index]
            .iter()
            .any(|other| other.pubkey == admin.pubkey || other.node_id == admin.node_id)
        {
            bail!("an admin is listed twice");
        }
    }
    if roster.seq == 0 {
        if roster.admins.is_empty() && roster.signature.is_empty() {
            return Ok(());
        }
        bail!("an admin list with admins has a sequence");
    }
    verify_bytes(&key.0, &roster.message(), &roster.signature)
}

/// What anyone may know about a network, signed by the network key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct NetworkCard {
    pub(crate) key: NetworkKey,
    pub(crate) seq: u64,
    pub(crate) issued_at: i64,
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) organization: String,
    pub(crate) listing: NetworkListing,
    pub(crate) admission: Admission,
    pub(crate) connections: Connections,
    /// The network's dedicated relays, by key or DNS name: never an IP
    /// (`relay_hint_keys`).
    #[serde(default)]
    pub(crate) relay_hints: Vec<String>,
    pub(crate) signature: String,
}

/// The fields a card copies from the settings; a save that changes none of
/// them leaves the card as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CardFields {
    pub(crate) name: String,
    pub(crate) organization: String,
    pub(crate) listing: NetworkListing,
    pub(crate) admission: Admission,
    pub(crate) connections: Connections,
    pub(crate) relay_hints: Vec<String>,
}

impl CardFields {
    pub(crate) fn from_settings(settings: &NetworkSettings, relay_peers: &[String]) -> Self {
        Self {
            name: settings.public_name.trim().to_string(),
            organization: settings.organization.trim().to_string(),
            listing: settings.listing,
            admission: settings.admission,
            connections: settings.connections,
            relay_hints: relay_hint_keys(relay_peers),
        }
    }
}

impl NetworkCard {
    pub(crate) fn fields(&self) -> CardFields {
        CardFields {
            name: self.name.clone(),
            organization: self.organization.clone(),
            listing: self.listing,
            admission: self.admission,
            connections: self.connections,
            relay_hints: self.relay_hints.clone(),
        }
    }

    fn message(&self) -> Vec<u8> {
        labelled(
            CARD_LABEL,
            &(
                &self.key,
                self.seq,
                self.issued_at,
                &self.name,
                &self.organization,
                self.listing,
                self.admission,
                self.connections,
                &self.relay_hints,
            ),
        )
    }
}

pub(crate) fn sign_card(
    signing_key: &SigningKey,
    seq: u64,
    fields: CardFields,
    now: i64,
) -> Result<NetworkCard> {
    let mut card = NetworkCard {
        key: NetworkKey::of_signing_key(signing_key),
        seq,
        issued_at: now,
        name: fields.name,
        organization: fields.organization,
        listing: fields.listing,
        admission: fields.admission,
        connections: fields.connections,
        relay_hints: fields.relay_hints,
        signature: String::new(),
    };
    card.signature = sign_bytes(signing_key, &card.message());
    verify_card(&card)?;
    Ok(card)
}

/// Whether the card is signed by the key it names. A card proves itself:
/// who handed it over does not matter.
pub(crate) fn verify_card(card: &NetworkCard) -> Result<()> {
    if card.seq == 0 {
        bail!("a card has a sequence");
    }
    if card.name.trim().is_empty() {
        bail!("a card names its network");
    }
    if card.relay_hints.iter().any(|hint| hint_is_address(hint)) {
        bail!("a card carries no address");
    }
    verify_bytes(&card.key.0, &card.message(), &card.signature)
}

fn hint_is_address(hint: &str) -> bool {
    let host = hint
        .split("://")
        .nth(1)
        .unwrap_or(hint)
        .split('/')
        .next()
        .unwrap_or_default();
    let host = host.trim_start_matches('[');
    let host = host.split(']').next().unwrap_or(host);
    let host = host.rsplit_once(':').map_or(host, |(name, port)| {
        if port.chars().all(|glyph| glyph.is_ascii_digit()) && !name.contains(':') {
            name
        } else {
            host
        }
    });
    host.parse::<std::net::IpAddr>().is_ok()
}

/// Only relay hints with a key or a DNS name go into a card: `relay_peers`
/// also accepts a relay on a bare IP, and a card never carries an IP.
pub(crate) fn relay_hint_keys(relay_peers: &[String]) -> Vec<String> {
    let mut keys = Vec::new();
    for entry in relay_peers {
        if let Some(hint) = crate::p2p::relay_hint(entry) {
            if !keys.contains(&hint) {
                keys.push(hint);
            }
        }
    }
    keys
}

/// One network's verified state at a moment. Cheap to clone; read by the
/// free functions below.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AuthorityDocument {
    pub(crate) key: NetworkKey,
    pub(crate) roster: AdminRoster,
    /// Absent only on a membership joined before the network signed one; the
    /// own network always has its card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) card: Option<NetworkCard>,
}

impl AuthorityDocument {
    pub(crate) fn new(key: NetworkKey) -> Self {
        let roster = AdminRoster::empty(key.id());
        Self {
            key,
            roster,
            card: None,
        }
    }

    pub(crate) fn net(&self) -> NetworkId {
        self.key.id()
    }

    /// The principal, derived from the key. A key that is not one gives a
    /// principal no signature matches.
    pub(crate) fn principal(&self) -> AuthorityPrincipal {
        self.key.principal().unwrap_or_else(|_| AuthorityPrincipal {
            node_id: String::new(),
            peer_id: String::new(),
            pubkey: self.key.0.clone(),
        })
    }

    /// The principal and then every admin of the roster.
    pub(crate) fn admins(&self) -> Vec<AuthorityPrincipal> {
        std::iter::once(self.principal())
            .chain(self.roster.admins.iter().cloned())
            .collect()
    }

    /// Checks the document holds together: the roster is the key's, and the
    /// card, when present, is signed by the same key.
    pub(crate) fn validate(&self) -> Result<()> {
        verify_roster(&self.roster, &self.key)?;
        if let Some(card) = &self.card {
            if card.key != self.key {
                bail!("the card belongs to another network");
            }
            verify_card(card)?;
        }
        Ok(())
    }
}

/// Whether `issuer` (all three ids) is an admin of the network: its
/// principal or an admin of the roster.
pub(crate) fn control_issuer_is_admin(
    document: &AuthorityDocument,
    issuer: &AuthorityPrincipal,
) -> bool {
    issuer.pubkey == document.key.0 || document.roster.admins.iter().any(|admin| admin == issuer)
}

/// Whether `node_id` with `pubkey` is an admin of the network.
pub(crate) fn is_admin_key(document: &AuthorityDocument, node_id: &str, pubkey: &str) -> bool {
    pubkey == document.key.0
        || document
            .roster
            .admins
            .iter()
            .any(|admin| admin.node_id == node_id && admin.pubkey == pubkey)
}

/// Whether `node_id` is an admin of the network, whatever its key.
pub(crate) fn is_admin_node(document: &AuthorityDocument, node_id: &str) -> bool {
    document.admins().iter().any(|admin| admin.node_id == node_id)
}

/// An admin's level, as the screens show it.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum AdminLevel {
    Primary,
    Secondary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EffectiveAuthority {
    Principal,
    Admin,
}

/// What `subject` may do in the network, given the profile its operator
/// runs: nothing below `admin`.
pub(crate) fn effective_authority(
    document: &AuthorityDocument,
    subject: &AuthorityPrincipal,
    profile: NodeProfile,
) -> Option<EffectiveAuthority> {
    if profile != NodeProfile::Admin {
        return None;
    }
    if subject.pubkey == document.key.0 {
        return Some(EffectiveAuthority::Principal);
    }
    document
        .roster
        .admins
        .iter()
        .any(|admin| admin == subject)
        .then_some(EffectiveAuthority::Admin)
}

/// Envelope used on the control plane: it authenticates the operation and
/// the exact body hash, signed by an admin of the network. Inference frames
/// do not use it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct ControlEnvelope {
    pub(crate) version: u32,
    pub(crate) command_id: String,
    pub(crate) nonce: String,
    pub(crate) net: NetworkId,
    /// The roster `seq` the issuer held: a receiver behind it asks the
    /// issuer for the roster before refusing an admin it does not know yet.
    pub(crate) roster_seq: u64,
    pub(crate) issuer: AuthorityPrincipal,
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) body_hash: String,
    /// Unix seconds when the issuer signed; outside `CONTROL_WINDOW_SECS` of
    /// the receiver's clock the envelope is refused.
    pub(crate) issued_at: i64,
    pub(crate) signature: String,
}

impl ControlEnvelope {
    fn message(&self) -> Vec<u8> {
        labelled(
            CONTROL_LABEL,
            &(
                self.version,
                &self.command_id,
                &self.nonce,
                &self.net,
                self.roster_seq,
                &self.issuer,
                &self.method,
                &self.path,
                &self.body_hash,
                self.issued_at,
            ),
        )
    }
}

/// A receiver whose roster is older than the issuer's and does not know the
/// issuer: it should fetch the roster and check again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RosterBehind(pub(crate) u64);

impl std::fmt::Display for RosterBehind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the issuer holds a newer admin list (seq {})", self.0)
    }
}

impl std::error::Error for RosterBehind {}

pub(crate) fn sign_control_envelope(
    signing_key: &SigningKey,
    issuer: AuthorityPrincipal,
    document: &AuthorityDocument,
    method: &str,
    path: &str,
    body: &[u8],
) -> Result<ControlEnvelope> {
    sign_control_envelope_at(signing_key, issuer, document, method, path, body, unix_now())
}

pub(crate) fn sign_control_envelope_at(
    signing_key: &SigningKey,
    issuer: AuthorityPrincipal,
    document: &AuthorityDocument,
    method: &str,
    path: &str,
    body: &[u8],
    issued_at: i64,
) -> Result<ControlEnvelope> {
    if issuer.pubkey != hex::encode(signing_key.verifying_key().as_bytes()) {
        bail!("the envelope key does not match the issuer");
    }
    let mut envelope = ControlEnvelope {
        version: CONTROL_VERSION,
        command_id: uuid::Uuid::new_v4().simple().to_string(),
        nonce: hex::encode(uuid::Uuid::new_v4().as_bytes()),
        net: document.net(),
        roster_seq: document.roster.seq,
        issuer,
        method: method.to_ascii_uppercase(),
        path: path.to_string(),
        body_hash: hex::encode(Sha256::digest(body)),
        issued_at,
        signature: String::new(),
    };
    envelope.signature = sign_bytes(signing_key, &envelope.message());
    Ok(envelope)
}

/// Checks the envelope against the network, the request and the body.
pub(crate) fn verify_control_envelope(
    envelope: &ControlEnvelope,
    document: &AuthorityDocument,
    method: &str,
    path: &str,
    body: &[u8],
) -> Result<()> {
    if envelope.body_hash != hex::encode(Sha256::digest(body)) {
        bail!("control envelope outside the signed context");
    }
    verify_control_envelope_metadata(envelope, document, method, path)
}

/// The same check without the body, for the request extractor; the body
/// hash is checked once the body is read.
pub(crate) fn verify_control_envelope_metadata(
    envelope: &ControlEnvelope,
    document: &AuthorityDocument,
    method: &str,
    path: &str,
) -> Result<()> {
    if envelope.version != CONTROL_VERSION
        || envelope.net != document.net()
        || envelope.method != method.to_ascii_uppercase()
        || envelope.path != path
        || envelope.body_hash.len() != 64
        || !envelope.body_hash.chars().all(|glyph| glyph.is_ascii_hexdigit())
    {
        bail!("control envelope outside the signed context");
    }
    if (unix_now() - envelope.issued_at).abs() > CONTROL_WINDOW_SECS {
        bail!("control envelope outside the time window (clocks out of sync?)");
    }
    verify_bytes(&envelope.issuer.pubkey, &envelope.message(), &envelope.signature)?;
    if !control_issuer_is_admin(document, &envelope.issuer) {
        if envelope.roster_seq > document.roster.seq {
            return Err(RosterBehind(envelope.roster_seq).into());
        }
        bail!("the issuer is not an admin of the network");
    }
    Ok(())
}

/// Founds the own network on this machine's key when there is no authority
/// yet, and keeps its card in line with the saved settings. The name falls
/// back to `fallback_name` (the machine's name).
pub(crate) fn ensure_own_network(
    authority: &NetworkAuthority,
    signing_key: &SigningKey,
    settings: &NetworkSettings,
    relay_peers: &[String],
    fallback_name: &str,
) -> Result<bool> {
    authority.found(signing_key)?;
    let mut fields = CardFields::from_settings(settings, relay_peers);
    if fields.name.is_empty() {
        fields.name = fallback_name.to_string();
    }
    authority.refresh_card(signing_key, fields)
}

/// Removes the files of the trust chain the builds before the network key
/// identity kept (2026-12-20), with the ledgers beside them. They are never
/// read: the own network is founded again on the same key.
pub(crate) fn retire_old_trust_files() {
    let chain = crate::config::project_root().join(crate::config::retired_trust_filename());
    for path in [
        chain.clone(),
        chain.with_extension("replay.json"),
        chain.with_extension("revocations.json"),
        chain.with_extension("vouches.json"),
    ] {
        if path.exists() {
            match std::fs::remove_file(&path) {
                Ok(()) => tracing::info!("removed the retired trust file {}", path.display()),
                Err(error) => tracing::warn!("could not remove {}: {error}", path.display()),
            }
        }
    }
}

/// The card the test benches' networks start with, named after the
/// principal's machine.
#[cfg(test)]
pub(crate) fn test_card_fields(name: &str) -> CardFields {
    CardFields::from_settings(
        &NetworkSettings {
            public_name: name.to_string(),
            ..NetworkSettings::default()
        },
        &[],
    )
}

/// A signed card of a network no test bench is in, for fixtures that need
/// one to parse.
#[cfg(test)]
pub(crate) fn test_card(name: &str) -> NetworkCard {
    let key = SigningKey::from_bytes(&[77; 32]);
    sign_card(&key, 1, test_card_fields(name), unix_now()).expect("a test card")
}

#[cfg(test)]
pub(crate) fn test_card_json() -> serde_json::Value {
    serde_json::to_value(test_card("listed")).expect("a card serializes")
}

/// The version string of a document: `<roster seq>.<card seq>`.
pub(crate) fn version_of(document: &AuthorityDocument) -> String {
    format!(
        "{}.{}",
        document.roster.seq,
        document.card.as_ref().map_or(0, |card| card.seq)
    )
}

/// The two sequences of a version string, for comparing with one a peer
/// announces. `None` for anything that is not a version.
pub(crate) fn version_counters(version: &str) -> Option<(u64, u64)> {
    let (roster, card) = version.split_once('.')?;
    Some((roster.parse().ok()?, card.parse().ok()?))
}

/// The file a network's authority is kept in: `{key, roster, card}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredAuthority {
    key: NetworkKey,
    roster: AdminRoster,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    card: Option<NetworkCard>,
}

/// One network's live authority on this machine: its key, the newest verified
/// roster and card, kept in a file.
#[derive(Clone)]
pub(crate) struct NetworkAuthority {
    state: Arc<Mutex<Option<AuthorityDocument>>>,
    path: Option<PathBuf>,
    /// Local replay ledger; see `ReplayLedger`. Always locked after `state`
    /// when both are taken.
    replay: Arc<Mutex<ReplayLedger>>,
    /// The revocations this node holds (`membership::Revocation`), one per
    /// member, merged from what the admins sign.
    revocations: Arc<Mutex<RevocationLedger>>,
    /// The roster vouches this node has heard: one per member, the newest
    /// each admin signed (see `crate::membership::Vouch`).
    vouches: Arc<Mutex<VouchLedger>>,
}

impl NetworkAuthority {
    /// No network yet (a node before its first run), remembering where the
    /// file will live.
    pub(crate) fn empty_at(path: Option<PathBuf>) -> Self {
        Self::with(None, path)
    }

    fn with(document: Option<AuthorityDocument>, path: Option<PathBuf>) -> Self {
        Self {
            state: Arc::new(Mutex::new(document)),
            replay: Arc::new(Mutex::new(load_replay_ledger(path.as_deref()))),
            revocations: load_revocations(path.as_deref()),
            vouches: load_vouches(path.as_deref()),
            path,
        }
    }

    /// The authority in `path`, or none when the file is missing or does not
    /// hold together.
    pub(crate) fn load_or_empty(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref().to_path_buf();
        let document = std::fs::read_to_string(&path)
            .ok()
            .and_then(|content| {
                serde_json::from_str::<StoredAuthority>(&content)
                    .map_err(|error| {
                        tracing::warn!("unreadable network authority at {}: {error}", path.display())
                    })
                    .ok()
            })
            .map(|stored| AuthorityDocument {
                key: stored.key,
                roster: stored.roster,
                card: stored.card,
            })
            .filter(|document| match document.validate() {
                Ok(()) => true,
                Err(error) => {
                    tracing::warn!("network authority at {} refused: {error:#}", path.display());
                    false
                }
            });
        Self::with(document, Some(path))
    }

    /// A network held in memory only, for the test benches.
    #[cfg(test)]
    pub(crate) fn in_memory(document: AuthorityDocument) -> Result<Self> {
        document.validate()?;
        Ok(Self::with(Some(document), None))
    }

    pub(crate) fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Whether this machine knows the network at all.
    pub(crate) fn is_anchored(&self) -> bool {
        self.state.lock().expect("authority lock").is_some()
    }

    /// The network's state now. A node with no network answers a document
    /// for an empty key, which names no admin anyone can match.
    pub(crate) fn document(&self) -> AuthorityDocument {
        self.state
            .lock()
            .expect("authority lock")
            .clone()
            .unwrap_or_else(|| AuthorityDocument::new(NetworkKey(String::new())))
    }

    pub(crate) fn network_id(&self) -> Option<NetworkId> {
        self.state
            .lock()
            .expect("authority lock")
            .as_ref()
            .map(AuthorityDocument::net)
    }

    pub(crate) fn principal(&self) -> AuthorityPrincipal {
        self.document().principal()
    }

    pub(crate) fn card(&self) -> Option<NetworkCard> {
        self.document().card
    }

    /// Starts a network on this machine's own key (the first run), or keeps
    /// the one already there when it is the same key.
    pub(crate) fn found(&self, signing_key: &SigningKey) -> Result<AuthorityDocument> {
        let key = NetworkKey::of_signing_key(signing_key);
        let mut state = self.state.lock().expect("authority lock");
        match state.as_ref() {
            Some(document) if document.key == key => return Ok(document.clone()),
            Some(_) => bail!("this machine already holds another network's authority"),
            None => {}
        }
        let document = AuthorityDocument::new(key);
        self.persist(&document)?;
        *state = Some(document.clone());
        Ok(document)
    }

    /// Takes a network handed over at admission: its key, roster and card,
    /// all verified. Refuses to replace another network.
    pub(crate) fn adopt(&self, document: AuthorityDocument) -> Result<()> {
        document.validate()?;
        let mut state = self.state.lock().expect("authority lock");
        if let Some(current) = state.as_ref() {
            if current.key != document.key {
                bail!("this machine already holds another network's authority");
            }
        }
        self.persist(&document)?;
        *state = Some(document);
        Ok(())
    }

    /// Takes a roster newer than the one held, verified against the key.
    /// `Ok(false)` for one that is not newer.
    pub(crate) fn adopt_roster(&self, roster: AdminRoster) -> Result<bool> {
        let mut state = self.state.lock().expect("authority lock");
        let Some(current) = state.as_mut() else {
            bail!("no network to take an admin list for");
        };
        verify_roster(&roster, &current.key)?;
        if roster.seq <= current.roster.seq {
            return Ok(false);
        }
        let mut next = current.clone();
        next.roster = roster;
        self.persist(&next)?;
        *current = next;
        Ok(true)
    }

    /// Takes a card newer than the one held, signed by the network key.
    /// `Ok(false)` for one that is not newer.
    pub(crate) fn adopt_card(&self, card: NetworkCard) -> Result<bool> {
        let mut state = self.state.lock().expect("authority lock");
        let Some(current) = state.as_mut() else {
            bail!("no network to take a card for");
        };
        if card.key != current.key {
            bail!("the card belongs to another network");
        }
        verify_card(&card)?;
        if current.card.as_ref().is_some_and(|known| card.seq <= known.seq) {
            return Ok(false);
        }
        let mut next = current.clone();
        next.card = Some(card);
        self.persist(&next)?;
        *current = next;
        Ok(true)
    }

    /// The principal signs the card again when the settings changed one of
    /// its fields (or there is none yet). Answers whether it changed.
    pub(crate) fn refresh_card(&self, signing_key: &SigningKey, fields: CardFields) -> Result<bool> {
        let document = self.document();
        if NetworkKey::of_signing_key(signing_key) != document.key {
            bail!("only the principal signs the network's card");
        }
        if document.card.as_ref().is_some_and(|card| card.fields() == fields) {
            return Ok(false);
        }
        if fields.name.is_empty() {
            bail!("a card names its network");
        }
        let seq = document.card.as_ref().map_or(1, |card| card.seq + 1);
        let card = sign_card(signing_key, seq, fields, unix_now())?;
        self.adopt_card(card)
    }

    /// The principal signs a new roster: the current admins changed by
    /// `change`. Answers the roster it adopted.
    pub(crate) fn change_roster(
        &self,
        signing_key: &SigningKey,
        change: impl FnOnce(&mut Vec<AuthorityPrincipal>),
    ) -> Result<AdminRoster> {
        let document = self.document();
        if NetworkKey::of_signing_key(signing_key) != document.key {
            bail!("only the principal signs the admin list");
        }
        let mut admins = document.roster.admins.clone();
        change(&mut admins);
        let roster = sign_roster(signing_key, document.roster.seq + 1, admins, unix_now())?;
        self.adopt_roster(roster.clone())?;
        Ok(roster)
    }

    /// What `subject` may do in this network, given its operator's profile.
    pub(crate) fn effective_authority(
        &self,
        subject: &AuthorityPrincipal,
        profile: NodeProfile,
    ) -> Option<EffectiveAuthority> {
        if !self.is_anchored() {
            return None;
        }
        effective_authority(&self.document(), subject, profile)
    }

    /// The version members announce and compare: the roster's and the
    /// card's sequences (`<roster>.<card>`).
    pub(crate) fn version(&self) -> String {
        version_of(&self.document())
    }

    /// Takes the newer roster and the newer card of a copy of the same
    /// network. `Ok(true)` when anything changed.
    pub(crate) fn reconcile(&self, incoming: AuthorityDocument) -> Result<bool> {
        incoming.validate()?;
        let current = self.document();
        if !self.is_anchored() || incoming.key != current.key {
            bail!("the copy belongs to another network");
        }
        let mut changed = self.adopt_roster(incoming.roster)?;
        if let Some(card) = incoming.card {
            changed |= self.adopt_card(card)?;
        }
        Ok(changed)
    }

    /// The principal lists `subject` as an admin (a no-op when it already is).
    pub(crate) fn add_admin(
        &self,
        signing_key: &SigningKey,
        subject: AuthorityPrincipal,
    ) -> Result<AdminRoster> {
        self.change_roster(signing_key, |admins| {
            if !admins.iter().any(|admin| admin.pubkey == subject.pubkey) {
                admins.push(subject);
            }
        })
    }

    /// The principal takes `subject` off the admin list.
    pub(crate) fn remove_admin(
        &self,
        signing_key: &SigningKey,
        subject: &AuthorityPrincipal,
    ) -> Result<AdminRoster> {
        if !self
            .document()
            .roster
            .admins
            .iter()
            .any(|admin| admin.pubkey == subject.pubkey)
        {
            bail!("{} is not a secondary admin", subject.node_id);
        }
        self.change_roster(signing_key, |admins| {
            admins.retain(|admin| admin.pubkey != subject.pubkey)
        })
    }

    /// No network, nothing on disk: for the test benches.
    #[cfg(test)]
    pub(crate) fn empty() -> Self {
        Self::empty_at(None)
    }

    /// The authority kept in `path`; an error when there is none to read.
    pub(crate) fn load(path: impl AsRef<Path>) -> Result<Self> {
        let authority = Self::load_or_empty(path.as_ref());
        if !authority.is_anchored() {
            bail!("no network authority in {}", path.as_ref().display());
        }
        Ok(authority)
    }

    /// A network founded on `signing_key`, in memory, for the test benches.
    /// `principal` must be that key's.
    #[cfg(test)]
    pub(crate) fn bootstrap_primary_in_memory(
        principal: AuthorityPrincipal,
        signing_key: &SigningKey,
    ) -> Result<Self> {
        if principal.pubkey != hex::encode(signing_key.verifying_key().as_bytes()) {
            bail!("the key is not the principal's");
        }
        let authority = Self::empty_at(None);
        authority.found(signing_key)?;
        authority.refresh_card(signing_key, test_card_fields(&principal.node_id))?;
        Ok(authority)
    }

    /// The same, kept in `path`.
    #[cfg(test)]
    pub(crate) fn bootstrap_primary(
        path: impl AsRef<Path>,
        principal: AuthorityPrincipal,
        signing_key: &SigningKey,
    ) -> Result<Self> {
        if principal.pubkey != hex::encode(signing_key.verifying_key().as_bytes()) {
            bail!("the key is not the principal's");
        }
        let authority = Self::empty_at(Some(path.as_ref().to_path_buf()));
        authority.found(signing_key)?;
        authority.refresh_card(signing_key, test_card_fields(&principal.node_id))?;
        Ok(authority)
    }

    /// Consume a signed control command before its handler mutates anything.
    /// The nonce and command id are durable in the local replay ledger until
    /// the envelope's time window closes, so retrying a captured envelope
    /// cannot replay a control action, not even after a process restart.
    pub(crate) fn consume_control_replay(&self, envelope: &ControlEnvelope) -> Result<()> {
        if !self.record_replay(
            &envelope.nonce,
            &envelope.command_id,
            None,
            Some(envelope.issued_at.saturating_add(CONTROL_WINDOW_SECS)),
        )? {
            bail!("control command was already processed");
        }
        Ok(())
    }

    /// Records the nonce/command pair in the local ledger and saves it. `false`
    /// when either was already there. Expired entries are dropped here.
    fn record_replay(
        &self,
        nonce: &str,
        command_id: &str,
        offer_id: Option<&str>,
        expires_at: Option<i64>,
    ) -> Result<bool> {
        if nonce.is_empty() || command_id.is_empty() {
            bail!("incomplete administrative replay record");
        }
        let now = unix_now();
        let mut ledger = self.replay.lock().expect("replay ledger lock poisoned");
        ledger
            .entries
            .retain(|entry| entry.expires_at.is_none_or(|expires| expires >= now));
        if ledger
            .entries
            .iter()
            .any(|entry| entry.nonce == nonce || entry.command_id == command_id)
        {
            return Ok(false);
        }
        ledger.entries.push(ReplayEntry {
            nonce: nonce.to_string(),
            command_id: command_id.to_string(),
            offer_id: offer_id.map(str::to_string),
            expires_at,
        });
        let path = self.path.as_deref().map(replay_path_for);
        persist_json(&*ledger, path.as_deref(), false)?;
        Ok(true)
    }

    /// When the member `node_id` was last revoked, whatever its key.
    pub(crate) fn revoked_node_at(&self, node_id: &str) -> Option<i64> {
        self.revocations
            .lock()
            .expect("revocation lock poisoned")
            .entries
            .iter()
            .filter(|entry| entry.sub == node_id)
            .map(|entry| entry.revoked_at)
            .max()
    }

    /// Every revocation this node holds.
    pub(crate) fn revocations(&self) -> Vec<crate::membership::Revocation> {
        self.revocations
            .lock()
            .expect("revocation lock poisoned")
            .entries
            .clone()
    }

    /// Adds the entries that hold against the chain and are new, keeping
    /// the latest per member, and saves the list. Returns the ones
    /// that were added.
    pub(crate) fn merge_revocations(
        &self,
        incoming: Vec<crate::membership::Revocation>,
    ) -> Vec<crate::membership::Revocation> {
        let document = self.document();
        let mut ledger = self.revocations.lock().expect("revocation lock poisoned");
        let mut added = Vec::new();
        for entry in incoming {
            if crate::membership::verify_revocation(&entry, &document).is_err() {
                continue;
            }
            let newest = ledger
                .entries
                .iter()
                .filter(|known| known.sub == entry.sub)
                .map(|known| known.revoked_at)
                .max();
            if newest.is_some_and(|newest| newest >= entry.revoked_at) {
                continue;
            }
            ledger.entries.retain(|known| known.sub != entry.sub);
            ledger.entries.push(entry.clone());
            added.push(entry);
        }
        if !added.is_empty() {
            let path = self.path.as_deref().map(revocations_path_for);
            if let Err(error) = persist_json(&*ledger, path.as_deref(), false) {
                tracing::warn!("could not save the revocation list: {error:#}");
            }
        }
        added
    }

    /// Every roster vouch this node holds.
    pub(crate) fn vouches(&self) -> Vec<crate::membership::Vouch> {
        self.vouches
            .lock()
            .expect("vouch lock poisoned")
            .entries
            .clone()
    }

    /// Takes the vouches that hold against the chain and keeps the newest
    /// per member - the newer approval wins, and an equal one the newer
    /// signature. Each entry carries an admin's own signature and is
    /// checked on its own, so whoever sent it does not matter, as with the
    /// revocations. Entries an admin stopped renewing age out on their own
    /// (verified on read); the list drops the ones older than a day past
    /// their window when it is saved.
    pub(crate) fn merge_vouches(
        &self,
        incoming: Vec<crate::membership::Vouch>,
    ) -> Vec<crate::membership::Vouch> {
        let document = self.document();
        let now = chrono::Utc::now().timestamp();
        let mut ledger = self.vouches.lock().expect("vouch lock poisoned");
        let mut added = Vec::new();
        for entry in incoming {
            if crate::membership::verify_vouch(&entry, &document, now).is_err() {
                continue;
            }
            let known_newer = ledger
                .entries
                .iter()
                .filter(|known| known.sub == entry.sub)
                .any(|known| {
                    (known.admitted_at, known.issued_at) >= (entry.admitted_at, entry.issued_at)
                });
            if known_newer {
                continue;
            }
            ledger.entries.retain(|known| known.sub != entry.sub);
            ledger.entries.push(entry.clone());
            added.push(entry);
        }
        let stale = now - crate::membership::VOUCH_FRESH_SECS - 24 * 60 * 60;
        ledger.entries.retain(|entry| entry.issued_at > stale);
        if !added.is_empty() {
            let path = self.path.as_deref().map(vouches_path_for);
            if let Err(error) = persist_json(&*ledger, path.as_deref(), false) {
                tracing::warn!("could not save the roster vouches: {error:#}");
            }
        }
        added
    }

    /// The role the roster vouches give `node_id` now: a vouch that holds
    /// against the chain and is fresh, with the approval newer than the
    /// node's last ban. `None` when this node holds no vouch for it.
    pub(crate) fn vouched_role(
        &self,
        node_id: &str,
        now: i64,
    ) -> Option<crate::config::EnrollmentRole> {
        self.vouched(node_id, now).map(|vouch| vouch.role)
    }

    /// Whether the roster vouches give `node_id` the right to consume: a
    /// visitor, or a worker admitted with its visitor half (need-to-know
    /// workers spec, 3.2). The same checks as [`Self::vouched_role`].
    pub(crate) fn vouched_consumer(&self, node_id: &str, now: i64) -> bool {
        self.vouched(node_id, now).is_some_and(|vouch| {
            vouch.role == crate::config::EnrollmentRole::Visitor || vouch.also_visitor
        })
    }

    fn vouched(&self, node_id: &str, now: i64) -> Option<crate::membership::Vouch> {
        let document = self.document();
        let ledger = self.vouches.lock().expect("vouch lock poisoned");
        let vouch = ledger.entries.iter().find(|entry| entry.sub == node_id)?;
        crate::membership::verify_vouch(vouch, &document, now).ok()?;
        if self
            .revocations
            .lock()
            .expect("revocation lock poisoned")
            .entries
            .iter()
            .filter(|entry| entry.sub == node_id)
            .map(|entry| entry.revoked_at)
            .max()
            .is_some_and(|revoked| vouch.admitted_at <= revoked)
        {
            return None;
        }
        Some(vouch.clone())
    }

    /// Whether any member still holds a vouch of this chain: signed by its
    /// admins, for its network, fresh and not cut by a ban. The ledger file is
    /// read as saved, so it can keep entries that hold no more - another
    /// network's (a single-network member's ledger from before multi-network
    /// membership) or ones nobody renews; those name no member.
    pub(crate) fn has_vouched_members(&self, now: i64) -> bool {
        self.vouches()
            .iter()
            .any(|vouch| self.vouched_role(&vouch.sub, now).is_some())
    }

    /// How many entries the local replay ledger holds.
    #[cfg(test)]
    pub(crate) fn replay_len(&self) -> usize {
        self.replay
            .lock()
            .expect("replay ledger lock poisoned")
            .entries
            .len()
    }


    fn persist(&self, document: &AuthorityDocument) -> Result<()> {
        let stored = StoredAuthority {
            key: document.key.clone(),
            roster: document.roster.clone(),
            card: document.card.clone(),
        };
        persist_json(&stored, self.path.as_deref(), true)
    }
}

/// How old a temporary file of [`persist_json`] must be before a later write
/// of the same file takes it for a leftover. Far longer than one write, so a
/// concurrent write's file is never taken.
const STALE_TEMP_AGE: std::time::Duration = std::time::Duration::from_secs(60);

/// Writes through a temporary file + rename, with `0600` permission on Unix.
/// A write that fails removes its temporary file (a full disk used to leave
/// an empty one behind on every keeper tick), and each write sweeps the
/// leftovers of earlier ones, such as a process killed mid-write.
pub(crate) fn persist_json<T: Serialize>(value: &T, path: Option<&Path>, pretty: bool) -> Result<()> {
    let Some(path) = path else { return Ok(()) };
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("trust file without a parent folder"))?;
    std::fs::create_dir_all(parent)?;
    let prefix = format!(".{}.tmp-", path.file_name().unwrap_or_default().to_string_lossy());
    remove_stale_temps(parent, &prefix);
    let temp = parent.join(format!("{prefix}{}", Uuid::new_v4().simple()));
    let bytes = if pretty {
        serde_json::to_vec_pretty(value)?
    } else {
        serde_json::to_vec(value)?
    };
    let written = write_private(&temp, &bytes).and_then(|()| {
        std::fs::rename(&temp, path)
            .with_context(|| format!("could not install {}", path.display()))
    });
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// Writes `bytes` to `temp` with `0600` permission on Unix.
fn write_private(temp: &Path, bytes: &[u8]) -> Result<()> {
    std::fs::write(temp, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(temp, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Removes the files in `dir` named `prefix...` older than [`STALE_TEMP_AGE`]:
/// temporary files of earlier writes that never reached their rename.
fn remove_stale_temps(dir: &Path, prefix: &str) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with(prefix) {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age >= STALE_TEMP_AGE);
        if stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}


pub(crate) fn fingerprint_of(pubkey: &str) -> String {
    hex::encode(Sha256::digest(pubkey.as_bytes()))
}

/// The fingerprint an operator compares: the network's id.
pub(crate) fn anchor_fingerprint(document: &AuthorityDocument) -> String {
    document.net().0
}

#[cfg(test)]
#[path = "network_authority_tests.rs"]
mod tests;
