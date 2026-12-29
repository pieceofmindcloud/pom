use super::*;

fn key(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

fn principal_of(signing_key: &SigningKey) -> AuthorityPrincipal {
    NetworkKey::of_signing_key(signing_key).principal().unwrap()
}

fn fields(name: &str) -> CardFields {
    CardFields {
        name: name.into(),
        organization: "Lab".into(),
        listing: NetworkListing::Public,
        admission: Admission::Ask,
        connections: Connections::OwnRelays,
        relay_hints: Vec::new(),
        attestations: false,
    }
}

#[test]
fn a_cards_attestations_flag_is_signed_apart_from_its_body() {
    let signing_key = key(4);
    let plain = sign_card(&signing_key, 1, fields("Lab"), 100).unwrap();
    assert!(!plain.attestations);
    assert!(plain.flags_signature.is_empty());
    let text = serde_json::to_value(&plain).unwrap();
    assert!(text.get("attestations").is_none(), "an unflagged card reads as before");

    let flagged = sign_card(
        &signing_key,
        2,
        CardFields { attestations: true, ..fields("Lab") },
        100,
    )
    .unwrap();
    assert!(verify_card(&flagged).is_ok());
    // A node that does not know the flag drops it and still verifies the body.
    let mut older: serde_json::Value = serde_json::to_value(&flagged).unwrap();
    older.as_object_mut().unwrap().remove("attestations");
    older.as_object_mut().unwrap().remove("flags_signature");
    let older: NetworkCard = serde_json::from_value(older).unwrap();
    assert!(verify_card(&older).is_ok());
    // A flag nobody signed is refused.
    let mut forged = plain.clone();
    forged.attestations = true;
    assert!(verify_card(&forged).is_err());
    let mut moved = flagged.clone();
    moved.flags_signature = plain.signature.clone();
    assert!(verify_card(&moved).is_err());
}

fn temp_path(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pom-authority-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

#[test]
fn the_id_of_a_key_is_the_fingerprint_of_its_hex() {
    let network = NetworkKey::of_signing_key(&key(1));
    assert_eq!(network.id().0, crate::network_authority::fingerprint_of(network.as_str()));
}

#[test]
fn the_principal_derives_from_the_key() {
    let signing_key = key(1);
    let principal = principal_of(&signing_key);
    assert_eq!(
        principal.node_id,
        crate::identity::NodeId::from_pubkey(&signing_key.verifying_key()).0
    );
    assert_eq!(
        Some(principal.peer_id.clone()),
        crate::identity::trust_peer_id_from_hex(&principal.pubkey)
    );
}

#[test]
fn a_roster_holds_only_for_its_key() {
    let owner = key(1);
    let roster = sign_roster(&owner, 1, vec![principal_of(&key(2))], 10).unwrap();
    assert!(verify_roster(&roster, &NetworkKey::of_signing_key(&owner)).is_ok());

    // Signed by a stranger, for the owner's network: refused.
    let mut forged = sign_roster(&key(9), 1, vec![principal_of(&key(2))], 10).unwrap();
    forged.net = NetworkKey::of_signing_key(&owner).id();
    assert!(verify_roster(&forged, &NetworkKey::of_signing_key(&owner)).is_err());

    // Another network's roster: refused.
    assert!(verify_roster(&roster, &NetworkKey::of_signing_key(&key(9))).is_err());
}

#[test]
fn a_roster_lists_neither_the_principal_nor_anyone_twice() {
    let owner = key(1);
    assert!(sign_roster(&owner, 1, vec![principal_of(&owner)], 10).is_err());
    assert!(sign_roster(&owner, 1, vec![principal_of(&key(2)), principal_of(&key(2))], 10).is_err());
}

#[test]
fn the_empty_roster_holds_unsigned_and_only_empty() {
    let network = NetworkKey::of_signing_key(&key(1));
    assert!(verify_roster(&AdminRoster::empty(network.id()), &network).is_ok());
    let mut padded = AdminRoster::empty(network.id());
    padded.admins.push(principal_of(&key(2)));
    assert!(verify_roster(&padded, &network).is_err());
}

#[test]
fn a_card_round_trips_and_a_changed_field_breaks_it() {
    let card = sign_card(&key(1), 1, fields("Lab cluster"), 10).unwrap();
    let carried: NetworkCard = serde_json::from_str(&serde_json::to_string(&card).unwrap()).unwrap();
    assert!(verify_card(&carried).is_ok());
    let mut renamed = carried;
    renamed.name = "Other".into();
    assert!(verify_card(&renamed).is_err());
}

#[test]
fn a_card_carries_no_address() {
    let mut with_ip = fields("Lab");
    with_ip.relay_hints = vec!["https://203.0.113.7:443/".into()];
    assert!(sign_card(&key(1), 1, with_ip, 10).is_err());
    let mut with_name = fields("Lab");
    with_name.relay_hints = vec!["https://relay.example.org/".into()];
    assert!(sign_card(&key(1), 1, with_name, 10).is_ok());
}

#[test]
fn admins_are_the_principal_and_the_roster() {
    let owner = key(1);
    let mut document = AuthorityDocument::new(NetworkKey::of_signing_key(&owner));
    let secondary = principal_of(&key(2));
    document.roster = sign_roster(&owner, 1, vec![secondary.clone()], 10).unwrap();
    assert!(control_issuer_is_admin(&document, &principal_of(&owner)));
    assert!(control_issuer_is_admin(&document, &secondary));
    assert!(is_admin_key(&document, &secondary.node_id, &secondary.pubkey));
    assert!(!is_admin_key(&document, &secondary.node_id, &principal_of(&key(3)).pubkey));
    assert!(!control_issuer_is_admin(&document, &principal_of(&key(3))));
    assert_eq!(
        effective_authority(&document, &principal_of(&owner), NodeProfile::Admin),
        Some(EffectiveAuthority::Principal)
    );
    assert_eq!(
        effective_authority(&document, &secondary, NodeProfile::Admin),
        Some(EffectiveAuthority::Admin)
    );
    assert_eq!(effective_authority(&document, &secondary, NodeProfile::Worker), None);
}

#[test]
fn the_authority_keeps_only_newer_rosters_and_cards() {
    let owner = key(1);
    let authority = NetworkAuthority::empty_at(Some(temp_path("authority.json")));
    authority.found(&owner).unwrap();
    let secondary = principal_of(&key(2));

    let first = authority.change_roster(&owner, |admins| admins.push(secondary.clone())).unwrap();
    assert_eq!(first.seq, 1);
    assert!(is_admin_key(&authority.document(), &secondary.node_id, &secondary.pubkey));
    let second = authority.change_roster(&owner, |admins| admins.clear()).unwrap();
    assert_eq!(second.seq, 2);
    assert!(!is_admin_key(&authority.document(), &secondary.node_id, &secondary.pubkey));
    // The older roster comes back: not taken.
    assert!(!authority.adopt_roster(first).unwrap());
    assert!(!is_admin_key(&authority.document(), &secondary.node_id, &secondary.pubkey));

    assert!(authority.refresh_card(&owner, fields("Lab cluster")).unwrap());
    assert!(!authority.refresh_card(&owner, fields("Lab cluster")).unwrap());
    let old = authority.card().unwrap();
    assert!(authority.refresh_card(&owner, fields("Renamed")).unwrap());
    assert!(!authority.adopt_card(old).unwrap());
    assert_eq!(authority.card().unwrap().name, "Renamed");
    assert_eq!(authority.card().unwrap().seq, 2);
}

#[test]
fn only_the_principal_signs_the_roster_and_the_card() {
    let authority = NetworkAuthority::empty_at(None);
    authority.found(&key(1)).unwrap();
    assert!(authority.change_roster(&key(2), |_| {}).is_err());
    assert!(authority.refresh_card(&key(2), fields("Lab")).is_err());
}

#[test]
fn the_authority_survives_a_reload() {
    let owner = key(1);
    let path = temp_path("authority.json");
    let authority = NetworkAuthority::empty_at(Some(path.clone()));
    authority.found(&owner).unwrap();
    authority.refresh_card(&owner, fields("Lab")).unwrap();
    authority.change_roster(&owner, |admins| admins.push(principal_of(&key(2)))).unwrap();

    let reloaded = NetworkAuthority::load_or_empty(&path);
    assert_eq!(reloaded.document(), authority.document());

    // A tampered card costs only the card: the roster still verifies.
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let mut stored = saved.clone();
    stored["card"]["name"] = "forged".into();
    std::fs::write(&path, stored.to_string()).unwrap();
    let reloaded = NetworkAuthority::load_or_empty(&path);
    assert!(reloaded.is_anchored());
    assert!(reloaded.card().is_none(), "the forged card is dropped");
    assert_eq!(reloaded.document().roster, authority.document().roster);

    // A tampered roster is not taken at all.
    let mut stored = saved;
    stored["roster"]["seq"] = 9.into();
    std::fs::write(&path, stored.to_string()).unwrap();
    assert!(!NetworkAuthority::load_or_empty(&path).is_anchored());
}

#[test]
fn a_card_signed_as_hidden_is_dropped_and_signed_again() {
    // `hidden` (listed on the LAN all the time) was merged into `private`:
    // it reads as private, so a card signed with it no longer verifies.
    let owner = key(1);
    let path = temp_path("authority.json");
    let authority = NetworkAuthority::empty_at(Some(path.clone()));
    authority.found(&owner).unwrap();
    authority.change_roster(&owner, |admins| admins.push(principal_of(&key(2)))).unwrap();
    // The card as a build with `hidden` signed it.
    let mut card = sign_card(&owner, 1, fields("Lab"), 10).unwrap();
    let hidden_message = labelled(
        CARD_LABEL,
        &(
            &card.key,
            card.seq,
            card.issued_at,
            &card.name,
            &card.organization,
            "hidden",
            card.admission,
            card.connections,
            &card.relay_hints,
        ),
    );
    card.signature = sign_bytes(&owner, &hidden_message);
    let mut written = serde_json::to_value(&card).unwrap();
    written["listing"] = "hidden".into();
    let mut stored: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    stored["card"] = written;
    std::fs::write(&path, stored.to_string()).unwrap();

    let reloaded = NetworkAuthority::load_or_empty(&path);
    assert!(reloaded.card().is_none());
    assert_eq!(
        reloaded.document().roster.admins.len(),
        1,
        "the roster survives"
    );
    let mut settings = NetworkSettings::default();
    settings.public_name = "Lab".into();
    assert!(ensure_own_network(&reloaded, &owner, &settings, &[], "machine").unwrap());
    assert_eq!(reloaded.card().unwrap().listing, NetworkListing::Private);
}

#[test]
fn a_machine_holds_one_network_per_authority() {
    let authority = NetworkAuthority::empty_at(None);
    authority.found(&key(1)).unwrap();
    assert!(authority.found(&key(1)).is_ok());
    assert!(authority.found(&key(2)).is_err());
    assert!(authority
        .adopt(AuthorityDocument::new(NetworkKey::of_signing_key(&key(2))))
        .is_err());
}

fn document_with(owner: &SigningKey, admins: Vec<AuthorityPrincipal>) -> AuthorityDocument {
    let mut document = AuthorityDocument::new(NetworkKey::of_signing_key(owner));
    if !admins.is_empty() {
        document.roster = sign_roster(owner, 1, admins, 10).unwrap();
    }
    document
}

#[test]
fn an_envelope_from_an_admin_passes_and_a_strangers_does_not() {
    let owner = key(1);
    let secondary = key(2);
    let document = document_with(&owner, vec![principal_of(&secondary)]);
    let envelope =
        sign_control_envelope(&secondary, principal_of(&secondary), &document, "post", "/x", b"{}")
            .unwrap();
    assert!(verify_control_envelope(&envelope, &document, "POST", "/x", b"{}").is_ok());
    assert!(verify_control_envelope(&envelope, &document, "POST", "/y", b"{}").is_err());
    assert!(verify_control_envelope(&envelope, &document, "POST", "/x", b"[]").is_err());

    // A member signs its calls too: the envelope proves who signed, and the
    // route decides what that issuer may do.
    let member = key(3);
    let envelope =
        sign_control_envelope(&member, principal_of(&member), &document, "POST", "/x", b"{}")
            .unwrap();
    assert!(verify_control_envelope(&envelope, &document, "POST", "/x", b"{}").is_ok());
    assert!(!control_issuer_is_admin(&document, &envelope.issuer));
    assert!(!roster_behind(&envelope, &document), "same roster: nothing to fetch");
}

#[test]
fn an_envelope_from_an_admin_this_node_does_not_know_yet_asks_for_the_roster() {
    let owner = key(1);
    let newer = key(2);
    let issuer_view = document_with(&owner, vec![principal_of(&newer)]);
    let receiver_view = document_with(&owner, Vec::new());
    let envelope =
        sign_control_envelope(&newer, principal_of(&newer), &issuer_view, "POST", "/x", b"{}")
            .unwrap();
    assert!(verify_control_envelope(&envelope, &receiver_view, "POST", "/x", b"{}").is_ok());
    assert!(roster_behind(&envelope, &receiver_view));
    assert!(!roster_behind(&envelope, &issuer_view));
}

#[test]
fn an_old_envelope_is_refused() {
    let owner = key(1);
    let document = document_with(&owner, Vec::new());
    let envelope = sign_control_envelope_at(
        &owner,
        principal_of(&owner),
        &document,
        "POST",
        "/x",
        b"{}",
        unix_now() - CONTROL_WINDOW_SECS - 10,
    )
    .unwrap();
    assert!(verify_control_envelope(&envelope, &document, "POST", "/x", b"{}").is_err());
}

/// A card names relays by host name; a relay on a bare IP in `relay_peers`
/// stays out.
#[test]
fn a_card_carries_relay_names_and_no_address() {
    let settings = crate::config::NetworkSettings {
        public_name: "POM".into(),
        ..Default::default()
    };
    let fields = CardFields::from_settings(
        &settings,
        &[
            "https://relay.example.org".into(),
            "http://198.51.100.1:52777".into(),
        ],
    );
    assert_eq!(fields.relay_hints, vec!["https://relay.example.org/"]);
}
