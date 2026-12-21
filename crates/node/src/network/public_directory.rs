//! Federated discovery records for public networks.
//!
//! Replicas are deliberately untrusted transport. A publisher signs the
//! complete public-network descriptor and pays a small proof-of-work cost.
//! Every node can query several replicas, merge the signed records locally,
//! and publish the records it knows to the same set. This gives the federation
//! eventual convergence without making a POM-operated service a trust root.

use anyhow::{bail, Context, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) const PUBLIC_DIRECTORY_VERSION: u32 = 3;
pub(crate) const PUBLIC_DIRECTORY_POW_BITS: u8 = 16;
pub(crate) const PUBLIC_DIRECTORY_MAX_RECORD_TTL_SECS: i64 = 7 * 24 * 60 * 60;
pub(crate) const PUBLIC_DIRECTORY_CLOCK_SKEW_SECS: i64 = 5 * 60;
pub(crate) const PUBLIC_DIRECTORY_MAX_RECORDS: usize = 1024;
pub(crate) const PUBLIC_DIRECTORY_MAX_REPLICAS: usize = 16;
pub(crate) const PUBLIC_DIRECTORY_RECORD_MAX_AGE_SECS: i64 = 7 * 24 * 60 * 60;
pub(crate) const PUBLIC_DIRECTORY_ENV: &str = "POM_PUBLIC_DIRECTORY";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct PublicDirectorySettings {
    pub replicas: Vec<String>,
}

impl PublicDirectorySettings {
    pub(crate) fn from_urls<I, S>(urls: I) -> Result<Self>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut replicas = Vec::new();
        let mut seen = HashSet::new();
        for raw in urls {
            let raw = raw.as_ref().trim();
            if raw.is_empty() {
                continue;
            }
            let parsed =
                url::Url::parse(raw).with_context(|| format!("invalid directory ticket: {raw}"))?;
            if !matches!(parsed.scheme(), "http" | "https")
                || parsed.host_str().is_none()
                || !parsed.username().is_empty()
                || parsed.password().is_some()
                || parsed.query().is_some()
                || parsed.fragment().is_some()
            {
                bail!("directory ticket must be an HTTP(S) URL without credentials or query");
            }
            let normalized = raw.trim_end_matches('/').to_string();
            if seen.insert(normalized.clone()) {
                replicas.push(normalized);
            }
        }
        if replicas.len() > PUBLIC_DIRECTORY_MAX_REPLICAS {
            bail!(
                "the public directory accepts at most {} tickets",
                PUBLIC_DIRECTORY_MAX_REPLICAS
            );
        }
        Ok(Self { replicas })
    }

    pub(crate) fn from_csv(value: &str) -> Result<Self> {
        Self::from_urls(value.split(',').map(str::trim))
    }

    pub(crate) fn effective_with_env(self) -> Result<Self> {
        let Some(value) = std::env::var_os(PUBLIC_DIRECTORY_ENV) else {
            return Ok(self);
        };
        let env = Self::from_csv(&value.to_string_lossy())?;
        let mut urls = self.replicas;
        urls.extend(env.replicas);
        Self::from_urls(urls.drain(..))
    }
}

/// The signed part of a directory record. `discovered_via` is intentionally
/// absent: it is a local UI annotation and must not affect the network
/// identity or its signature.
///
/// There is no address here. The network is found by the publisher's key
/// (`publisher_pubkey`, the same as the principal's and the pkarr record's)
/// and by the relay URLs in `relay_hints` (host names); nobody's IP is ever listed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct PublicDirectoryNetwork {
    pub cluster_id: String,
    /// The network protocol its principal speaks; 0 from an older build.
    #[serde(default)]
    pub protocol: u32,
    pub name: String,
    pub fingerprint: String,
    /// The network's signed public settings; its key is the publisher's.
    pub card: crate::network_authority::NetworkCard,
    pub organization: String,
    pub description: String,
    pub rules: String,
    pub channels: String,
    pub country_code: String,
    pub country_name: String,
    pub city: String,
    pub geo_label: String,
    pub admission: crate::config::Admission,
    /// Enrollment roles the publisher advertises as open; empty means closed.
    #[serde(default)]
    pub accepted_enrollments: crate::config::AcceptedEnrollments,
    /// The publisher answers `Info` requests with models, nodes and VRAM.
    #[serde(default)]
    pub public_stats: bool,
    /// The publisher's lobby carries a conversation (its network Chat is on).
    /// Left out of the signed bytes when false, so a record signed before
    /// the field existed still verifies.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lobby_chat: bool,
    pub location: Option<crate::config::NetworkLocation>,
    #[serde(default)]
    pub relay_hints: Vec<String>,
    #[serde(default)]
    pub directory_replicas: Vec<String>,
    /// The principal took the network out of the listing (discovery off):
    /// the record supersedes the earlier ones so hosts drop the network
    /// before it expires. Left out of the signed bytes when false, so a
    /// record signed before the field existed still verifies.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub withdrawn: bool,
}

/// Cap on relays in a public record.
pub(crate) const PUBLIC_DIRECTORY_MAX_RELAY_HINTS: usize = 8;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct SignedPublicDirectoryRecord {
    pub version: u32,
    pub publisher_pubkey: String,
    pub sequence: u64,
    pub issued_at: i64,
    pub expires_at: i64,
    pub network: PublicDirectoryNetwork,
    pub pow_nonce: u64,
    pub signature: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MergeOutcome {
    Inserted,
    Replaced,
    Duplicate,
    Stale,
}

impl SignedPublicDirectoryRecord {
    pub(crate) fn sign(
        signing_key: &SigningKey,
        sequence: u64,
        issued_at: i64,
        network: PublicDirectoryNetwork,
    ) -> Result<Self> {
        let mut record = Self {
            version: PUBLIC_DIRECTORY_VERSION,
            publisher_pubkey: hex::encode(signing_key.verifying_key().as_bytes()),
            sequence,
            issued_at,
            expires_at: issued_at + PUBLIC_DIRECTORY_MAX_RECORD_TTL_SECS,
            network,
            pow_nonce: 0,
            signature: String::new(),
        };
        record.validate_unsigned()?;
        while !record.has_valid_pow() {
            record.pow_nonce = record
                .pow_nonce
                .checked_add(1)
                .context("proof of work exhausted the nonce")?;
        }
        record.signature = hex::encode(signing_key.sign(&record.signing_bytes()).to_bytes());
        Ok(record)
    }

    pub(crate) fn validate(&self, now: i64) -> Result<()> {
        self.validate_unsigned()?;
        if self.issued_at > now + PUBLIC_DIRECTORY_CLOCK_SKEW_SECS {
            bail!("directory record is in the future");
        }
        if self.expires_at <= now {
            bail!("directory record expired");
        }
        if now.saturating_sub(self.issued_at) > PUBLIC_DIRECTORY_RECORD_MAX_AGE_SECS {
            bail!("directory record is too old");
        }
        if !self.has_valid_pow() {
            bail!("invalid directory proof of work");
        }
        let signature_bytes: [u8; 64] = hex::decode(&self.signature)
            .context("directory signature is not hexadecimal")?
            .as_slice()
            .try_into()
            .map_err(|_| anyhow::anyhow!("directory signature has an invalid size"))?;
        let signature = Signature::from_bytes(&signature_bytes);
        let public_key_bytes: [u8; 32] = hex::decode(&self.publisher_pubkey)
            .context("directory publisher is not hexadecimal")?
            .as_slice()
            .try_into()
            .map_err(|_| anyhow::anyhow!("directory publisher has an invalid size"))?;
        let public_key = VerifyingKey::from_bytes(&public_key_bytes)
            .context("directory publisher is invalid")?;
        public_key
            .verify(&self.signing_bytes(), &signature)
            .context("directory signature does not match")?;
        Ok(())
    }

    fn validate_unsigned(&self) -> Result<()> {
        if self.version != PUBLIC_DIRECTORY_VERSION {
            bail!("public directory version not supported");
        }
        if self.publisher_pubkey.len() != 64
            || self.sequence == 0
            || self.issued_at <= 0
            || self.expires_at <= self.issued_at
            || self.expires_at - self.issued_at > PUBLIC_DIRECTORY_MAX_RECORD_TTL_SECS
        {
            bail!("directory time metadata is invalid");
        }
        validate_network(&self.network)
    }

    fn signing_bytes(&self) -> Vec<u8> {
        #[derive(Serialize)]
        struct Unsigned<'a> {
            version: u32,
            publisher_pubkey: &'a str,
            sequence: u64,
            issued_at: i64,
            expires_at: i64,
            network: &'a PublicDirectoryNetwork,
            pow_nonce: u64,
        }
        serde_json::to_vec(&Unsigned {
            version: self.version,
            publisher_pubkey: &self.publisher_pubkey,
            sequence: self.sequence,
            issued_at: self.issued_at,
            expires_at: self.expires_at,
            network: &self.network,
            pow_nonce: self.pow_nonce,
        })
        .expect("directory record only contains serializable types")
    }

    fn has_valid_pow(&self) -> bool {
        has_leading_zero_bits(
            &Sha256::digest(self.signing_bytes()),
            PUBLIC_DIRECTORY_POW_BITS,
        )
    }

    pub(crate) fn record_hash(&self) -> String {
        hex::encode(Sha256::digest(self.signing_bytes()))
    }
}

fn validate_network(network: &PublicDirectoryNetwork) -> Result<()> {
    for (label, value) in [
        ("cluster_id", &network.cluster_id),
        ("name", &network.name),
        ("fingerprint", &network.fingerprint),
    ] {
        if value.trim().is_empty() {
            bail!("required public field missing: {label}");
        }
        if value.len() > 64 * 1024 {
            bail!("public field too large: {label}");
        }
    }
    crate::network_authority::verify_card(&network.card)
        .context("the record's network card does not verify")?;
    if network.directory_replicas.len() > PUBLIC_DIRECTORY_MAX_REPLICAS {
        bail!("the record announces too many tickets");
    }
    PublicDirectorySettings::from_urls(network.directory_replicas.iter())?;
    if network.relay_hints.len() > PUBLIC_DIRECTORY_MAX_RELAY_HINTS {
        bail!("the record announces too many relays");
    }
    for relay in &network.relay_hints {
        if crate::p2p::relay_hint(relay).is_none() {
            bail!("a public record relay must be a relay URL with a host name, never an IP");
        }
    }
    Ok(())
}

fn has_leading_zero_bits(digest: &[u8], bits: u8) -> bool {
    let full_bytes = usize::from(bits / 8);
    let remaining_bits = bits % 8;
    digest.iter().take(full_bytes).all(|byte| *byte == 0)
        && (remaining_bits == 0
            || digest
                .get(full_bytes)
                .is_some_and(|byte| *byte >> (8 - remaining_bits) == 0))
}

pub(crate) fn merge_record(
    records: &mut Vec<SignedPublicDirectoryRecord>,
    incoming: SignedPublicDirectoryRecord,
    now: i64,
) -> Result<MergeOutcome> {
    incoming.validate(now)?;
    prune_records(records, now);
    if let Some(index) = records.iter().position(|record| {
        record.publisher_pubkey == incoming.publisher_pubkey && record.sequence == incoming.sequence
    }) {
        if records[index].record_hash() == incoming.record_hash() {
            return Ok(MergeOutcome::Duplicate);
        }
        if incoming.record_hash() < records[index].record_hash() {
            records[index] = incoming;
            return Ok(MergeOutcome::Replaced);
        }
        return Ok(MergeOutcome::Stale);
    }
    if records.iter().any(|record| {
        record.publisher_pubkey == incoming.publisher_pubkey && record.sequence > incoming.sequence
    }) {
        return Ok(MergeOutcome::Stale);
    }
    records.retain(|record| {
        record.publisher_pubkey != incoming.publisher_pubkey || record.sequence >= incoming.sequence
    });
    if records.len() >= PUBLIC_DIRECTORY_MAX_RECORDS {
        bail!("the directory cache reached the record limit");
    }
    records.push(incoming);
    Ok(MergeOutcome::Inserted)
}

pub(crate) fn prune_records(records: &mut Vec<SignedPublicDirectoryRecord>, now: i64) {
    records.retain(|record| {
        record.expires_at > now
            && now.saturating_sub(record.issued_at) <= PUBLIC_DIRECTORY_RECORD_MAX_AGE_SECS
    });
}

pub(crate) fn current_time_secs() -> Result<i64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("local clock before the Unix epoch")?
        .as_secs()
        .try_into()
        .context("local clock outside the supported range")?)
}

pub(crate) fn next_sequence() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("local clock before the Unix epoch")?
        .as_millis()
        .try_into()
        .context("directory sequence outside the supported range")?)
}

#[cfg(test)]
impl PublicDirectoryNetwork {
    pub(crate) fn test_fixture_for_hosts() -> Self {
        Self::test_fixture()
    }

    fn test_fixture() -> Self {
        Self {
            protocol: crate::network::NETWORK_PROTOCOL,
            cluster_id: "cluster-test".to_string(),
            name: "Public test network".to_string(),
            fingerprint: "a".repeat(64),
            card: crate::network_authority::test_card("Public test network"),
            organization: "POM".to_string(),
            description: String::new(),
            rules: String::new(),
            channels: String::new(),
            country_code: "BR".to_string(),
            country_name: "Brasil".to_string(),
            city: "Curitiba".to_string(),
            geo_label: "br.curitiba".to_string(),
            admission: crate::config::Admission::Automatic,
            accepted_enrollments: Default::default(),
            public_stats: false,
            lobby_chat: false,
            location: None,
            relay_hints: Vec::new(),
            directory_replicas: vec!["https://directory.example".to_string()],
            withdrawn: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;

    #[test]
    fn signed_record_requires_valid_signature_and_proof_of_work() {
        let signing_key = SigningKey::from_bytes(&[7; 32]);
        let network = PublicDirectoryNetwork::test_fixture();
        let record = SignedPublicDirectoryRecord::sign(&signing_key, 1, 1_700_000_000, network)
            .expect("fixture should be signable");

        record
            .validate(1_700_000_001)
            .expect("record should validate");
        let mut tampered = record.clone();
        tampered.network.name.push_str(" adulterada");
        assert!(tampered.validate(1_700_000_001).is_err());
    }

    /// A public record names relays by a host name. An IP does not pass,
    /// in a URL or bare.
    #[test]
    fn relay_hints_must_be_host_names_not_addresses() {
        let mut network = PublicDirectoryNetwork::test_fixture();
        network.relay_hints = vec!["https://relay.example.org/".to_string()];
        assert!(validate_network(&network).is_ok());
        network.relay_hints = vec!["198.51.100.1:42777".to_string()];
        assert!(validate_network(&network).is_err());
        network.relay_hints = vec!["http://198.51.100.1:52777".to_string()];
        assert!(validate_network(&network).is_err());
    }

    #[test]
    fn merge_keeps_the_highest_sequence_and_rejects_stale_records() {
        let signing_key = SigningKey::from_bytes(&[8; 32]);
        let older = SignedPublicDirectoryRecord::sign(
            &signing_key,
            1,
            1_700_000_000,
            PublicDirectoryNetwork::test_fixture(),
        )
        .expect("older fixture should be signable");
        let newer = SignedPublicDirectoryRecord::sign(
            &signing_key,
            2,
            1_700_000_001,
            PublicDirectoryNetwork::test_fixture(),
        )
        .expect("newer fixture should be signable");
        let mut records = vec![newer.clone()];

        assert_eq!(
            merge_record(&mut records, older, 1_700_000_002).expect("merge should work"),
            MergeOutcome::Stale
        );
        assert_eq!(records, vec![newer]);
    }

    #[test]
    fn merge_removes_older_versions_of_the_same_publisher() {
        let signing_key = SigningKey::from_bytes(&[9; 32]);
        let older = SignedPublicDirectoryRecord::sign(
            &signing_key,
            1,
            1_700_000_000,
            PublicDirectoryNetwork::test_fixture(),
        )
        .expect("older fixture should be signable");
        let newer = SignedPublicDirectoryRecord::sign(
            &signing_key,
            2,
            1_700_000_001,
            PublicDirectoryNetwork::test_fixture(),
        )
        .expect("newer fixture should be signable");
        let mut records = vec![older];

        assert_eq!(
            merge_record(&mut records, newer.clone(), 1_700_000_002)
                .expect("new version should merge"),
            MergeOutcome::Inserted
        );
        assert_eq!(records, vec![newer]);
    }

    #[test]
    fn bootstrap_urls_are_normalized_and_bounded() {
        let settings = PublicDirectorySettings::from_urls([
            " https://directory-a.example/ ",
            "https://directory-a.example",
            "http://directory-b.example/base",
        ])
        .expect("bootstrap URLs should be accepted");

        assert_eq!(
            settings.replicas,
            vec![
                "https://directory-a.example",
                "http://directory-b.example/base",
            ]
        );
    }
}
