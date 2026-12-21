use super::*;
use crate::network_authority::{sign_card, test_card_fields, NetworkKey};

/// Cheap costs: the format is under test, not Argon2id's strength.
const FAST: KdfCost = KdfCost { m: 64, t: 1, p: 1 };
const PASSPHRASE: &str = "correct horse battery";

fn payload_for(signing_key: &SigningKey, db: &[u8]) -> BackupPayload {
    let mut authority = AuthorityDocument::new(NetworkKey::of_signing_key(signing_key));
    authority.card = Some(sign_card(signing_key, 4, test_card_fields("Lab"), 100).unwrap());
    BackupPayload {
        node_key: hex::encode(signing_key.to_bytes()),
        authority,
        network_db: b64().encode(db),
        connection_key: "ck-1".into(),
        machine_name: Some("lab-1".into()),
        network: crate::config::NetworkSettings::default(),
        made_at: 1_000,
    }
}

#[test]
fn a_backup_opens_with_its_passphrase_only() {
    let key = SigningKey::from_bytes(&[7u8; 32]);
    let payload = payload_for(&key, b"db");
    let sealed = seal(&payload, PASSPHRASE, FAST).unwrap();
    assert_eq!(open(&sealed, PASSPHRASE).unwrap(), payload);
    assert_eq!(open(&sealed, "correct horse battery!"), Err(Unreadable));
}

#[test]
fn a_short_passphrase_is_refused() {
    let key = SigningKey::from_bytes(&[7u8; 32]);
    assert!(seal(&payload_for(&key, b"db"), "eleven char", FAST).is_err());
    assert!(passphrase_is_long_enough("twelve chars"));
}

#[test]
fn a_damaged_or_tampered_file_is_unreadable() {
    let key = SigningKey::from_bytes(&[7u8; 32]);
    let sealed = seal(&payload_for(&key, b"db"), PASSPHRASE, FAST).unwrap();

    let mut cut = sealed.clone();
    cut.ciphertext.truncate(cut.ciphertext.len() - 8);
    assert_eq!(open(&cut, PASSPHRASE), Err(Unreadable));

    // The header is bound: a changed cost does not open, even when the
    // derivation would succeed.
    let mut header = sealed.clone();
    header.kdf.t = 2;
    assert_eq!(open(&header, PASSPHRASE), Err(Unreadable));

    // A forged header asking for more memory than the cap is not derived.
    let mut greedy = sealed;
    greedy.kdf.m = KdfCost::MAX_M + 1;
    assert_eq!(open(&greedy, PASSPHRASE), Err(Unreadable));
}

#[test]
fn a_backup_of_another_machines_network_is_refused() {
    let key = SigningKey::from_bytes(&[7u8; 32]);
    let mut payload = payload_for(&key, b"db");
    payload.node_key = hex::encode([8u8; 32]);
    assert!(signing_key_of(&payload).is_err());
}

#[test]
fn a_restore_writes_the_key_the_database_and_a_newer_card() {
    let dir = std::env::temp_dir().join(format!("pom-restore-{}", uuid::Uuid::new_v4().simple()));
    let targets = RestoreTargets {
        node_key: dir.join(".pom-node.key"),
        authority: dir.join(".pom-authority.json"),
        network_db: dir.clone(),
    };
    let key = SigningKey::from_bytes(&[9u8; 32]);
    let payload = payload_for(&key, b"the network rows");

    let restored = write_restored(&payload, &targets, 2_000).unwrap();

    assert_eq!(
        std::fs::read_to_string(&targets.node_key).unwrap(),
        hex::encode(key.to_bytes())
    );
    let net = payload.authority.net();
    assert_eq!(
        std::fs::read(targets.network_db_file(&net)).unwrap(),
        b"the network rows"
    );
    let card = restored.card.clone().unwrap();
    assert_eq!(card.seq, 5);
    assert_eq!(card.fields(), payload.authority.card.clone().unwrap().fields());
    restored.validate().unwrap();

    // The file loads as the network's authority.
    let loaded = crate::network_authority::NetworkAuthority::load_or_empty(&targets.authority);
    assert_eq!(loaded.document(), restored);
    let _ = std::fs::remove_dir_all(&dir);
}
