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

// Wired into the node by phase 3 of the plan.
#![cfg_attr(not(test), allow(dead_code))]

use crate::admin_trust::AuthorityPrincipal;
use crate::config::{Admission, Connections, NetworkListing, NetworkSettings};
use crate::memberships::NetworkId;
use crate::profile::NodeProfile;
use anyhow::{bail, Context, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const ROSTER_LABEL: &[u8] = b"pom-admin-roster/v1\n";
const CARD_LABEL: &[u8] = b"pom-network-card/v1\n";
const CONTROL_LABEL: &[u8] = b"pom-control/v2\n";

/// The version of a control envelope signed under this module.
pub(crate) const CONTROL_VERSION: u32 = 2;

/// Validity of a control envelope, on either side of the receiver's clock.
pub(crate) const CONTROL_WINDOW_SECS: i64 = 5 * 60;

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

fn checks_out(principal: &AuthorityPrincipal) -> bool {
    verifying_key(&principal.pubkey).is_ok_and(|key| {
        crate::identity::NodeId::from_pubkey(&key).0 == principal.node_id
            && crate::identity::trust_peer_id(key.as_bytes()) == principal.peer_id
    })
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
/// among the admins, no admin twice and every entry's ids derived from its
/// key. The empty roster (`seq` 0) holds unsigned.
pub(crate) fn verify_roster(roster: &AdminRoster, key: &NetworkKey) -> Result<()> {
    if roster.net != key.id() {
        bail!("the admin list belongs to another network");
    }
    let principal = key.principal()?;
    for (index, admin) in roster.admins.iter().enumerate() {
        if admin.pubkey == principal.pubkey || admin.node_id == principal.node_id {
            bail!("the principal is not listed among the admins");
        }
        if !checks_out(admin) {
            bail!("an admin's ids do not derive from its key");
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

    pub(crate) fn id(&self) -> NetworkId {
        self.key.id()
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
    *issuer == document.principal() || document.roster.admins.iter().any(|admin| admin == issuer)
}

/// Whether `node_id` with `pubkey` is an admin of the network.
pub(crate) fn is_admin_key(document: &AuthorityDocument, node_id: &str, pubkey: &str) -> bool {
    document
        .admins()
        .iter()
        .any(|admin| admin.node_id == node_id && admin.pubkey == pubkey)
}

/// Whether `node_id` is an admin of the network, whatever its key.
pub(crate) fn is_admin_node(document: &AuthorityDocument, node_id: &str) -> bool {
    document.admins().iter().any(|admin| admin.node_id == node_id)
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
    if *subject == document.principal() {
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
    if !checks_out(&envelope.issuer) {
        bail!("the issuer's ids do not derive from its key");
    }
    if !control_issuer_is_admin(document, &envelope.issuer) {
        if envelope.roster_seq > document.roster.seq {
            return Err(RosterBehind(envelope.roster_seq).into());
        }
        bail!("the issuer is not an admin of the network");
    }
    Ok(())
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
}

impl NetworkAuthority {
    /// No network yet (a node before its first run), remembering where the
    /// file will live.
    pub(crate) fn empty_at(path: Option<PathBuf>) -> Self {
        Self {
            state: Arc::new(Mutex::new(None)),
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
        Self {
            state: Arc::new(Mutex::new(document)),
            path: Some(path),
        }
    }

    /// A network held in memory only, for the test benches.
    #[cfg(test)]
    pub(crate) fn in_memory(document: AuthorityDocument) -> Result<Self> {
        document.validate()?;
        Ok(Self {
            state: Arc::new(Mutex::new(Some(document))),
            path: None,
        })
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

    fn persist(&self, document: &AuthorityDocument) -> Result<()> {
        let stored = StoredAuthority {
            key: document.key.clone(),
            roster: document.roster.clone(),
            card: document.card.clone(),
        };
        crate::admin_trust::persist_json(&stored, self.path.as_deref(), true)
    }
}

#[cfg(test)]
#[path = "network_authority_tests.rs"]
mod tests;
