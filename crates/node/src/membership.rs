//! What membership needs beyond the network's roster. A machine that is not
//! an admin holds its role through the admission list the admins share
//! (`network_db.rs`), and a member asks an admin about a caller it does not
//! know (`Network::is_member_key`; network key identity spec, 4.5). The roster
//! vouches and the signed revocations this module used to hold were deleted
//! with that change (2026-12-20).
//!
//! The compact-JWT form below stays: `relay_pass` signs its passes with it,
//! under a header of its own.

use anyhow::{bail, Context, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::Serialize;

/// Clock difference tolerated between the issuer and whoever checks.
pub(crate) const CLOCK_LEEWAY_SECS: i64 = 30;

/// `header.claims.signature`, each part base64url without padding, signed by
/// `signing_key` over the first two. Shared with `relay_pass`, whose header
/// differs, so neither kind of token can pass for the other.
pub(crate) fn sign_compact<T: Serialize>(
    header: &str,
    claims: &T,
    signing_key: &SigningKey,
) -> Result<String> {
    let signed = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(header),
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims)?)
    );
    let signature = signing_key.sign(signed.as_bytes());
    Ok(format!(
        "{signed}.{}",
        URL_SAFE_NO_PAD.encode(signature.to_bytes())
    ))
}

/// The claims of a compact token with exactly `header`, and a check of its
/// signature by the key `issuer_key` (hex) the claims name. The caller
/// checks what the claims mean, after this.
pub(crate) fn open_compact<T: serde::de::DeserializeOwned>(
    token: &str,
    header: &str,
    issuer_key: impl FnOnce(&T) -> String,
) -> Result<T> {
    let mut parts = token.split('.');
    let (Some(head), Some(body), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        bail!("a token has three parts");
    };
    if URL_SAFE_NO_PAD.decode(head).ok().as_deref() != Some(header.as_bytes()) {
        bail!("unsupported token header");
    }
    let claims: T =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(body).context("invalid token body")?)
            .context("invalid token claims")?;
    let raw: [u8; 32] = hex::decode(issuer_key(&claims))
        .context("invalid issuer key")?
        .as_slice()
        .try_into()
        .map_err(|_| anyhow::anyhow!("invalid issuer key size"))?;
    let key = VerifyingKey::from_bytes(&raw).context("invalid issuer key")?;
    let signature = Signature::from_slice(
        &URL_SAFE_NO_PAD
            .decode(signature)
            .context("invalid token signature")?,
    )
    .context("invalid token signature")?;
    key.verify(format!("{head}.{body}").as_bytes(), &signature)
        .context("the token signature does not match")?;
    Ok(claims)
}

/// Why a visitor's membership ended for inactivity (`AdmissionStatus::Expired`).
pub(crate) const REASON_EXPIRED: &str = "expired";

/// Why a membership ended by an admin's ban (`AdmissionStatus::Banned`).
pub(crate) const REASON_BANNED: &str = "banned";

/// How long an approved visitor may go unseen before its approval expires:
/// the principal marks it expired and only a new approval by an admin lets
/// it back. Workers do not expire.
pub(crate) const VISITOR_EXPIRY_SECS: i64 = 24 * 60 * 60;
