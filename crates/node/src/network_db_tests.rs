use super::*;
use crate::network_authority::{sign_roster, NetworkKey};
use crate::network_lobby::{AdmissionRecord, AdmissionStatus, LobbyCard};

fn key(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

fn principal_of(signing_key: &SigningKey) -> AuthorityPrincipal {
    NetworkKey::of_signing_key(signing_key).principal().unwrap()
}

/// A network owned by key 1 with key 2 as its secondary admin.
fn network() -> AuthorityDocument {
    let owner = key(1);
    let mut document = AuthorityDocument::new(NetworkKey::of_signing_key(&owner));
    document.roster = sign_roster(&owner, 1, vec![principal_of(&key(2))], 10).unwrap();
    document
}

fn db(document: &AuthorityDocument) -> NetworkDb {
    NetworkDb::in_memory(document.net()).unwrap()
}

fn record(node_id: &str, status: AdmissionStatus) -> AdmissionRecord {
    AdmissionRecord {
        node_id: node_id.into(),
        card: LobbyCard::default(),
        role: crate::config::EnrollmentRole::Worker,
        status,
        requested_at: "2026-12-20T00:00:00Z".into(),
        decided_at: None,
        account: None,
        validator: false,
        admin_delegated: false,
        last_seen_at: None,
    }
}

#[test]
fn a_row_round_trips_and_a_changed_value_breaks_it() {
    let document = network();
    let db = db(&document);
    let row = db
        .write(&key(2), &principal_of(&key(2)), &document, ADMISSIONS, "m", &record("m", AdmissionStatus::Approved))
        .unwrap();
    let carried: SharedRow = serde_json::from_str(&serde_json::to_string(&row).unwrap()).unwrap();
    assert!(verify_row(&carried, &document, now_ms()).is_ok());
    let mut changed = carried;
    changed.value = changed.value.replace("approved", "rejected");
    assert!(verify_row(&changed, &document, now_ms()).is_err());
}

#[test]
fn a_secondary_writes_admissions_but_not_the_principals_tables() {
    let document = network();
    let db = db(&document);
    let secondary = principal_of(&key(2));
    assert!(db.write(&key(2), &secondary, &document, ADMISSIONS, "m", &1).is_ok());
    for table in [SETTINGS, ROSTER, CARD, SIDECAR_LINKS] {
        assert!(db.write(&key(2), &secondary, &document, table, "", &1).is_err(), "{table}");
    }
    // Forged by hand and merged: refused the same.
    let forged = sign_row(&key(2), &secondary, &document.net(), SETTINGS, "", "{}".into(), now_ms()).unwrap();
    assert!(db.merge(vec![forged], &document).unwrap().is_empty());
    let principal = principal_of(&key(1));
    assert!(db.write(&key(1), &principal, &document, SETTINGS, "", &1).is_ok());
}

#[test]
fn a_strangers_row_and_a_row_from_the_future_are_refused() {
    let document = network();
    let db = db(&document);
    let stranger = sign_row(&key(3), &principal_of(&key(3)), &document.net(), ADMISSIONS, "m", "1".into(), now_ms()).unwrap();
    let ahead = sign_row(
        &key(2),
        &principal_of(&key(2)),
        &document.net(),
        ADMISSIONS,
        "m",
        "1".into(),
        now_ms() + (crate::membership::CLOCK_LEEWAY_SECS + 60) * 1000,
    )
    .unwrap();
    assert!(db.merge(vec![stranger, ahead], &document).unwrap().is_empty());
    assert!(db.rows().unwrap().is_empty());
}

#[test]
fn the_newer_of_a_ban_and_an_approval_wins_in_either_order() {
    let document = network();
    let approved = sign_row(
        &key(1),
        &principal_of(&key(1)),
        &document.net(),
        ADMISSIONS,
        "m",
        serde_json::to_string(&record("m", AdmissionStatus::Approved)).unwrap(),
        now_ms() - 1000,
    )
    .unwrap();
    let rejected = sign_row(
        &key(2),
        &principal_of(&key(2)),
        &document.net(),
        ADMISSIONS,
        "m",
        serde_json::to_string(&record("m", AdmissionStatus::Rejected)).unwrap(),
        now_ms(),
    )
    .unwrap();
    for order in [vec![approved.clone(), rejected.clone()], vec![rejected.clone(), approved.clone()]] {
        let db = db(&document);
        for row in order {
            db.merge(vec![row], &document).unwrap();
        }
        assert_eq!(db.admission("m").unwrap().unwrap().status, AdmissionStatus::Rejected);
    }
}

#[test]
fn merging_the_same_rows_twice_changes_nothing() {
    let document = network();
    let source = db(&document);
    source.write(&key(1), &principal_of(&key(1)), &document, SETTINGS, "", &"a").unwrap();
    let rows = source.rows().unwrap();
    let target = db(&document);
    assert_eq!(target.merge(rows.clone(), &document).unwrap().len(), 1);
    assert!(target.merge(rows, &document).unwrap().is_empty());
}

#[test]
fn a_row_from_an_admin_no_longer_listed_is_refused() {
    let document = network();
    let row = sign_row(&key(2), &principal_of(&key(2)), &document.net(), ADMISSIONS, "m", "1".into(), now_ms()).unwrap();
    let mut demoted = document.clone();
    demoted.roster = sign_roster(&key(1), 2, Vec::new(), 20).unwrap();
    assert!(db(&demoted).merge(vec![row], &demoted).unwrap().is_empty());
}

#[test]
fn two_admins_converge_in_one_exchange_each_way() {
    let document = network();
    let principal = db(&document);
    let secondary = db(&document);
    principal.write(&key(1), &principal_of(&key(1)), &document, SETTINGS, "", &"name").unwrap();
    principal.write(&key(1), &principal_of(&key(1)), &document, ADMISSIONS, "a", &1).unwrap();
    secondary.write(&key(2), &principal_of(&key(2)), &document, ADMISSIONS, "b", &2).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    secondary.write(&key(2), &principal_of(&key(2)), &document, ADMISSIONS, "a", &3).unwrap();
    assert_ne!(principal.digest().unwrap(), secondary.digest().unwrap());

    // The secondary sends its versions; the principal answers what is newer
    // on its side and asks for what is newer on the secondary's.
    let theirs = secondary.versions().unwrap();
    let to_secondary = principal.newer_than(&theirs).unwrap();
    let wanted = principal.wanted_from(&theirs).unwrap();
    secondary.merge(to_secondary, &document).unwrap();
    principal.merge(secondary.rows_for(&wanted).unwrap(), &document).unwrap();

    assert_eq!(principal.digest().unwrap(), secondary.digest().unwrap());
    assert_eq!(principal.get(ADMISSIONS, "a").unwrap().unwrap().value, "3");
    assert_eq!(principal.get(ADMISSIONS, "b").unwrap().unwrap().value, "2");
    assert_eq!(secondary.get(SETTINGS, "").unwrap().unwrap().value, "\"name\"");
}

#[test]
fn an_admission_reads_back_without_syncing_when_it_was_seen() {
    let document = network();
    let db = db(&document);
    let mut seen = record("m", AdmissionStatus::Approved);
    seen.last_seen_at = Some(1234);
    let row = db.set_admission(&key(1), &principal_of(&key(1)), &document, &seen).unwrap();
    assert!(!row.value.contains("last_seen_at"));
    assert_eq!(db.admission("m").unwrap().unwrap(), seen);
    assert_eq!(db.admissions().unwrap(), vec![seen]);
}

#[test]
fn a_database_belongs_to_one_network() {
    let path = std::env::temp_dir()
        .join(format!("pom-network-db-{}", uuid::Uuid::new_v4().simple()))
        .join("network.db");
    let document = network();
    NetworkDb::open(&path, document.net()).unwrap();
    assert!(NetworkDb::open(&path, document.net()).is_ok());
    assert!(NetworkDb::open(&path, NetworkKey::of_signing_key(&key(9)).id()).is_err());
}

#[test]
fn sidecar_links_replace_the_whole_list() {
    let document = network();
    let db = db(&document);
    let link = |model: &str| crate::catalog::SidecarLink {
        model_key: model.into(),
        kind: crate::catalog::SidecarKind::Mmproj,
        mode: crate::catalog::SidecarMode::File,
        file_name: Some("p.gguf".into()),
        size_bytes: Some(1),
        updated_at: String::new(),
        updated_by: String::new(),
    };
    let principal = principal_of(&key(1));
    db.set_sidecar_links(&key(1), &principal, &document, &[link("a"), link("b")]).unwrap();
    db.set_sidecar_links(&key(1), &principal, &document, &[link("b")]).unwrap();
    assert_eq!(db.sidecar_links().unwrap(), vec![link("b")]);
}
