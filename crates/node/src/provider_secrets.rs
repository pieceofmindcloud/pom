//! Provider API keys sealed with a key derived from the node's identity
//! (`.pom-node.key`), so `pom.db` never holds them in clear text
//! (spec `docs/superpowers/specs/2026-12-03-model-providers-design.md`).

use base64::Engine as _;
use chacha20poly1305::{
    aead::{Aead, AeadCore, KeyInit, OsRng, Payload},
    XChaCha20Poly1305, XNonce,
};
use sha2::{Digest, Sha256};

/// The label hashed with the node seed; a new scheme takes a new label and a
/// new `v<n>:` prefix.
const DOMAIN: &[u8] = b"pom/provider-keys/v1";
const PREFIX: &str = "v1:";
const NONCE_LEN: usize = 24;

/// Seals and opens provider keys. The derived key lives only in memory.
pub(crate) struct ProviderSecrets {
    cipher: XChaCha20Poly1305,
}

impl ProviderSecrets {
    /// From the node's 32-byte Ed25519 seed: `SHA-256(DOMAIN || seed)`.
    pub(crate) fn from_seed(seed: &[u8; 32]) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(DOMAIN);
        hasher.update(seed);
        let key = hasher.finalize();
        Self {
            cipher: XChaCha20Poly1305::new(&key),
        }
    }

    /// `owner \0 provider`: a ciphertext opens only in the row it was written for.
    fn aad(owner: &str, provider: &str) -> Vec<u8> {
        let mut aad = Vec::with_capacity(owner.len() + provider.len() + 1);
        aad.extend_from_slice(owner.as_bytes());
        aad.push(0);
        aad.extend_from_slice(provider.as_bytes());
        aad
    }

    /// `v1:` + base64(nonce || ciphertext), with a fresh random nonce.
    pub(crate) fn seal(&self, owner: &str, provider: &str, plain: &str) -> String {
        let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
        let aad = Self::aad(owner, provider);
        let sealed = self
            .cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: plain.as_bytes(),
                    aad: &aad,
                },
            )
            .expect("XChaCha20-Poly1305 encryption of a short key cannot fail");
        let mut bytes = nonce.to_vec();
        bytes.extend_from_slice(&sealed);
        format!(
            "{PREFIX}{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        )
    }

    /// The plain key, or `None` for anything that does not open here: another
    /// node identity, another row, a tampered or unknown value.
    pub(crate) fn open(&self, owner: &str, provider: &str, sealed: &str) -> Option<String> {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(sealed.strip_prefix(PREFIX)?)
            .ok()?;
        if bytes.len() <= NONCE_LEN {
            return None;
        }
        let (nonce, ciphertext) = bytes.split_at(NONCE_LEN);
        let aad = Self::aad(owner, provider);
        let plain = self
            .cipher
            .decrypt(
                XNonce::from_slice(nonce),
                Payload {
                    msg: ciphertext,
                    aad: &aad,
                },
            )
            .ok()?;
        String::from_utf8(plain).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_keys_open_with_the_same_seed() {
        let secrets = ProviderSecrets::from_seed(&[1; 32]);
        let sealed = secrets.seal("", "openai", "sk-abcd1234");
        assert!(sealed.starts_with("v1:"));
        assert!(!sealed.contains("sk-abcd1234"));
        assert_eq!(
            secrets.open("", "openai", &sealed).as_deref(),
            Some("sk-abcd1234")
        );
    }

    #[test]
    fn two_seals_differ() {
        let secrets = ProviderSecrets::from_seed(&[1; 32]);
        assert_ne!(
            secrets.seal("", "openai", "k"),
            secrets.seal("", "openai", "k")
        );
    }

    #[test]
    fn another_seed_cannot_open() {
        let sealed = ProviderSecrets::from_seed(&[1; 32]).seal("", "openai", "k");
        assert_eq!(
            ProviderSecrets::from_seed(&[2; 32]).open("", "openai", &sealed),
            None
        );
    }

    #[test]
    fn a_ciphertext_moved_to_another_row_fails() {
        let secrets = ProviderSecrets::from_seed(&[1; 32]);
        let sealed = secrets.seal("", "openai", "k");
        assert_eq!(secrets.open("", "xai", &sealed), None);
        assert_eq!(secrets.open("u1", "openai", &sealed), None);
    }

    #[test]
    fn garbage_and_unknown_versions_read_as_none() {
        let secrets = ProviderSecrets::from_seed(&[1; 32]);
        for sealed in ["v2:abc", "v1:!!", "", "v1:AAAA"] {
            assert_eq!(secrets.open("", "openai", sealed), None, "{sealed}");
        }
    }
}
