use super::*;
use crate::network_authority::NetworkAuthority;

fn principal_of(node_id: &str, key: &SigningKey) -> AuthorityPrincipal {
    AuthorityPrincipal::from_signing_key(node_id, &format!("peer-{node_id}"), key)
}

struct Chain {
    trust: NetworkAuthority,
    primary_key: SigningKey,
    primary: AuthorityPrincipal,
    secondary_key: SigningKey,
    secondary: AuthorityPrincipal,
}

fn chain() -> Chain {
    let primary_key = SigningKey::from_bytes(&[3; 32]);
    let secondary_key = SigningKey::from_bytes(&[4; 32]);
    // The principal's ids are its key's: the network names it by that key.
    let primary = crate::network_authority::NetworkKey::of_signing_key(&primary_key)
        .principal()
        .unwrap();
    let secondary = principal_of("secondary", &secondary_key);
    let trust =
        NetworkAuthority::bootstrap_primary_in_memory(primary.clone(), &primary_key)
            .unwrap();
    trust.add_admin(&primary_key, secondary.clone()).unwrap();
    Chain {
        trust,
        primary_key,
        primary,
        secondary_key,
        secondary,
    }
}

const NOW: i64 = 1_800_000_000;

/// Only an admin revokes, an admin is not revoked this way, and a tampered
/// entry is refused.
#[test]
fn a_revocation_holds_only_from_an_admin_against_a_member() {
    let chain = chain();
    let document = chain.trust.document();
    let outsider_key = SigningKey::from_bytes(&[9; 32]);
    let outsider = principal_of("outsider", &outsider_key);
    assert!(revoke(&outsider_key, &outsider, &document, "worker", NOW).is_err());
    assert!(revoke(
        &chain.secondary_key,
        &chain.secondary,
        &document,
        &chain.primary.node_id,
        NOW
    )
    .is_err());
    assert!(revoke(
        &chain.primary_key,
        &chain.primary,
        &document,
        "secondary",
        NOW
    )
    .is_err());

    let mut forged = revoke(
        &chain.secondary_key,
        &chain.secondary,
        &document,
        "worker",
        NOW,
    )
    .unwrap();
    forged.sub = "another-worker".into();
    assert!(verify_revocation(&forged, &document).is_err());
}

/// The lists of several admins merge: a forged entry is dropped, a repeat
/// adds nothing, and the latest ban of a member is the one kept.
#[test]
fn revocation_lists_merge_keeping_the_latest_ban() {
    let chain = chain();
    let document = chain.trust.document();
    let first = revoke(&chain.primary_key, &chain.primary, &document, "worker", NOW).unwrap();
    let later = revoke(
        &chain.secondary_key,
        &chain.secondary,
        &document,
        "worker",
        NOW + 5,
    )
    .unwrap();
    let mut forged = first.clone();
    forged.sub = "another-worker".into();

    assert_eq!(
        chain
            .trust
            .merge_revocations(vec![first.clone(), forged])
            .len(),
        1
    );
    assert!(chain.trust.merge_revocations(vec![first]).is_empty());
    assert_eq!(
        chain.trust.merge_revocations(vec![later.clone()]),
        vec![later]
    );
    assert_eq!(chain.trust.revoked_node_at("worker"), Some(NOW + 5));
    assert_eq!(chain.trust.revoked_node_at("another-worker"), None);
    assert_eq!(chain.trust.revocations().len(), 1);
}

#[test]
fn any_admin_signs_a_vouch_every_node_checks_against_the_chain_alone() {
    let chain = chain();
    let document = chain.trust.document();
    for (key, issuer) in [
        (&chain.primary_key, &chain.primary),
        (&chain.secondary_key, &chain.secondary),
    ] {
        let vouch = sign_vouch(
            key,
            issuer,
            &document,
            "worker",
            EnrollmentRole::Worker,
            NOW - 10,
            NOW,
        )
        .unwrap();
        assert_eq!(vouch.sub, "worker");
        assert_eq!(vouch.role, EnrollmentRole::Worker);
        assert_eq!(vouch.admitted_at, NOW - 10);
        assert_eq!(vouch.issued_at, NOW);
        // The other admin checks it knowing nothing about the member.
        verify_vouch(&vouch, &document, NOW).unwrap();
    }
}

#[test]
fn a_vouch_is_bound_to_its_network_its_signature_its_freshness_and_its_chain() {
    let chain = chain();
    let document = chain.trust.document();
    let vouch = sign_vouch(
        &chain.primary_key,
        &chain.primary,
        &document,
        "worker",
        EnrollmentRole::Visitor,
        NOW - 10,
        NOW,
    )
    .unwrap();
    // A vouch of another network is nothing here.
    let mut foreign = vouch.clone();
    foreign.net = "other-cluster".into();
    assert!(verify_vouch(&foreign, &document, NOW).is_err());
    // A forged signature does not hold.
    let mut forged = vouch.clone();
    forged.signature = "00".repeat(64);
    assert!(verify_vouch(&forged, &document, NOW).is_err());
    // One that stopped being renewed ages out; inside the window it holds.
    assert!(verify_vouch(
        &vouch,
        &document,
        NOW + VOUCH_FRESH_SECS + CLOCK_LEEWAY_SECS + 1
    )
    .is_err());
    assert!(verify_vouch(&vouch, &document, NOW + VOUCH_FRESH_SECS - 60).is_ok());
    // An admin of the chain is never vouched.
    assert!(sign_vouch(
        &chain.primary_key,
        &chain.primary,
        &document,
        &chain.primary.node_id,
        EnrollmentRole::Worker,
        NOW - 10,
        NOW,
    )
    .is_err());
    // A vouch signed by a stranger is refused at once.
    let stranger_key = SigningKey::from_bytes(&[9; 32]);
    let stranger = principal_of("stranger", &stranger_key);
    assert!(sign_vouch(
        &stranger_key,
        &stranger,
        &document,
        "worker",
        EnrollmentRole::Worker,
        NOW - 10,
        NOW,
    )
    .is_err());
}

#[test]
fn a_vouch_from_an_admin_the_chain_demotes_holds_nothing() {
    let chain = chain();
    let document = chain.trust.document();
    let vouch = sign_vouch(
        &chain.secondary_key,
        &chain.secondary,
        &document,
        "worker",
        EnrollmentRole::Worker,
        NOW - 10,
        NOW,
    )
    .unwrap();
    verify_vouch(&vouch, &document, NOW).unwrap();
    chain
        .trust
        .remove_admin(&chain.primary_key, &chain.secondary)
        .unwrap();
    // The check is against the chain as it stands now.
    assert!(verify_vouch(&vouch, &chain.trust.document(), NOW).is_err());
}

/// An expiry carries its reason under the signature: it verifies, a reason
/// stripped or swapped does not, and a ban without one signs as before.
#[test]
fn an_expiry_signs_its_reason() {
    let chain = chain();
    let document = chain.trust.document();
    let expiry = revoke_for(
        &chain.primary_key,
        &chain.primary,
        &document,
        "visitor",
        NOW,
        Some(REASON_EXPIRED),
    )
    .unwrap();
    assert!(verify_revocation(&expiry, &document).is_ok());
    let mut stripped = expiry.clone();
    stripped.reason = None;
    assert!(verify_revocation(&stripped, &document).is_err());
    let ban = revoke(
        &chain.primary_key,
        &chain.primary,
        &document,
        "visitor",
        NOW,
    )
    .unwrap();
    assert!(ban.reason.is_none());
    let json = serde_json::to_value(&ban).unwrap();
    assert!(json.get("reason").is_none(), "a ban serializes as it did");
}

/// The consume right of a worker is part of what the admin signs
/// (need-to-know workers spec, 3.2): flipping it breaks the signature, and a
/// visitor never carries it - its role already consumes.
#[test]
fn a_vouch_signs_the_visitor_half_of_a_worker() {
    let chain = chain();
    let document = chain.trust.document();
    let mut vouch = sign_vouch_as(
        &chain.primary_key,
        &chain.primary,
        &document,
        "worker",
        EnrollmentRole::Worker,
        true,
        NOW - 10,
        NOW,
    )
    .unwrap();
    assert!(vouch.also_visitor);
    verify_vouch(&vouch, &document, NOW).unwrap();
    vouch.also_visitor = false;
    assert!(verify_vouch(&vouch, &document, NOW).is_err());

    let visitor = sign_vouch_as(
        &chain.primary_key,
        &chain.primary,
        &document,
        "visitor",
        EnrollmentRole::Visitor,
        true,
        NOW - 10,
        NOW,
    )
    .unwrap();
    assert!(!visitor.also_visitor);
}
