//! The standby file of earlier releases, read once to migrate (spec
//! 2026-11-28, plan tasks 1.3 and 3.4).
//!
//! Before multi-network membership, joining another network put the own
//! network in **standby**: its trust root and its network block of the
//! config in one owner-only file, restored on leave. The own network is now
//! always on and a joined network is a membership, so nothing writes that
//! file any more; [`migrate_into_memberships`] reads one left by an earlier
//! release and [`discard`] removes it once the migrated config is saved.

use super::*;

/// What makes the primary network what it is: its trust root and the part of
/// the config that belongs to a network rather than to the machine.
#[derive(Serialize, Deserialize)]
struct PrimarySnapshot {
    trust_document: String,
    profile: crate::profile::NodeProfile,
    connection_key: String,
    network: crate::config::NetworkSettings,
    #[serde(default)]
    bootstrap_nodes: Vec<String>,
    #[serde(default)]
    relay_peers: Vec<String>,
    #[serde(default)]
    advertise_addr: Option<String>,
    #[serde(default)]
    blocked_nodes: Vec<String>,
    #[serde(default)]
    quic_enabled: bool,
    #[serde(default)]
    cluster_logs_enabled: bool,
    #[serde(default)]
    network_chat_enabled: bool,
}

pub(crate) fn standby_path() -> std::path::PathBuf {
    crate::config::project_root().join(format!(".{}-primary-network.json", crate::brand::slug()))
}

/// Writes a standby file as an earlier release did: the migration tests'
/// fixture.
#[cfg(test)]
fn save_primary_at(
    path: &std::path::Path,
    config: &crate::config::Config,
    document: &crate::admin_trust::AdminTrustDocument,
    own_pubkey: &str,
) -> anyhow::Result<bool> {
    if path.exists() || document.primary.pubkey != own_pubkey {
        return Ok(false);
    }
    let snapshot = PrimarySnapshot {
        trust_document: serde_json::to_string(document)?,
        profile: config.profile,
        connection_key: config.connection_key.clone(),
        network: config.network.clone(),
        bootstrap_nodes: config.bootstrap_nodes.clone(),
        relay_peers: config.relay_peers.clone(),
        advertise_addr: config.advertise_addr.clone(),
        blocked_nodes: config.blocked_nodes.clone(),
        quic_enabled: config.quic_enabled,
        cluster_logs_enabled: config.cluster_logs_enabled,
        network_chat_enabled: config.network_chat_enabled,
    };
    std::fs::write(path, serde_json::to_vec_pretty(&snapshot)?)
        .with_context(|| format!("write {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(true)
}

fn restore_primary_at(
    path: &std::path::Path,
    trust_path: &std::path::Path,
    config: &mut crate::config::Config,
) -> anyhow::Result<bool> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ok(false);
    };
    let snapshot: PrimarySnapshot =
        serde_json::from_str(&text).with_context(|| format!("read {}", path.display()))?;
    let document = crate::admin_trust::parse_transported(&snapshot.trust_document)?;
    crate::admin_trust::AdminTrust::install_document(trust_path.to_path_buf(), document)?;
    config.setup_pending = false;
    config.profile = snapshot.profile;
    config.connection_key = snapshot.connection_key;
    config.network = snapshot.network;
    config.bootstrap_nodes = snapshot.bootstrap_nodes;
    config.relay_peers = snapshot.relay_peers;
    config.advertise_addr = snapshot.advertise_addr;
    config.blocked_nodes = snapshot.blocked_nodes;
    config.quic_enabled = snapshot.quic_enabled;
    config.cluster_logs_enabled = snapshot.cluster_logs_enabled;
    config.network_chat_enabled = snapshot.network_chat_enabled;
    Ok(true)
}

/// Moves a node saved by an earlier release onto memberships (spec
/// 2026-11-28, section 9): the network it is a member of now becomes its
/// first remote membership, and the own network in standby comes back into
/// the top-level config. Returns `true` when `config` changed; the caller
/// saves it and only then calls [`discard`], so a crash in between runs the
/// migration again from the same standby file.
pub(crate) fn migrate_into_memberships(config: &mut crate::config::Config) -> anyhow::Result<bool> {
    migrate_into_memberships_at(
        &standby_path(),
        &crate::config::admin_trust_path(),
        &crate::config::project_root(),
        config,
    )
}

fn migrate_into_memberships_at(
    path: &std::path::Path,
    trust_path: &std::path::Path,
    root: &std::path::Path,
    config: &mut crate::config::Config,
) -> anyhow::Result<bool> {
    if !path.exists() {
        return Ok(false);
    }
    let Some(role) = crate::memberships::RemoteRole::from_profile(config.profile) else {
        // An admin with a standby file is not a member anywhere: an earlier
        // leave stopped before discarding it. With no chain on disk the own
        // network comes back from the file; with one, the own network is
        // already live and the file is stale. Either way the caller saves
        // and discards it.
        if !trust_path.exists() {
            restore_primary_at(path, trust_path, config)?;
        }
        return Ok(true);
    };
    let text = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let snapshot: PrimarySnapshot =
        serde_json::from_str(&text).with_context(|| format!("read {}", path.display()))?;
    let own_document = crate::admin_trust::parse_transported(&snapshot.trust_document)?;
    let own_id = crate::memberships::NetworkId::of_document(&own_document);

    // The foreign chain is the one on disk now. A run interrupted after it
    // moved finds it already in its membership folder.
    let foreign = if trust_path.exists() {
        let document =
            crate::admin_trust::AdminTrust::load_or_empty(trust_path.to_path_buf()).document();
        let id = crate::memberships::NetworkId::of_document(&document);
        let target = crate::memberships::membership_dir_in(root, &id).join("trust.json");
        std::fs::create_dir_all(target.parent().expect("membership dir"))?;
        crate::admin_trust::AdminTrust::install_document(&target, document)?;
        std::fs::remove_file(trust_path)
            .with_context(|| format!("remove {}", trust_path.display()))?;
        Some(id)
    } else {
        None
    };
    let Some(foreign_id) = foreign.or_else(|| {
        config
            .memberships
            .remote
            .first()
            .map(|m| m.network_id.clone())
    }) else {
        anyhow::bail!("the network this node is a member of has no trust chain on disk");
    };

    let membership = crate::memberships::RemoteMembership {
        network_id: foreign_id.clone(),
        display_name: config.network.public_name.clone(),
        role,
        connection_key: config.connection_key.clone(),
        network: config.network.clone(),
        bootstrap_nodes: config.bootstrap_nodes.clone(),
        relay_peers: config.relay_peers.clone(),
        delegated: config.admin_delegated,
        quotas: Default::default(),
        joined_at: chrono::Utc::now().timestamp(),
        inference_port: None,
        validator: false,
    };
    if config.memberships.get(&foreign_id).is_none() {
        config
            .memberships
            .insert(&own_id, membership)
            .map_err(|refusal| anyhow::anyhow!("{refusal}"))?;
    }
    config.admin_delegated = false;
    restore_primary_at(path, trust_path, config)?;
    Ok(true)
}

/// Removes the standby file, once the restored config is safely on disk.
pub(crate) fn discard() {
    if let Err(error) = std::fs::remove_file(standby_path()) {
        if error.kind() != std::io::ErrorKind::NotFound {
            warn!("could not remove the standby network: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(json: serde_json::Value) -> crate::config::Config {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn the_own_network_goes_to_standby_and_comes_back_as_it_was() {
        let dir = std::env::temp_dir().join(format!("pom-standby-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let standby = dir.join("standby.json");
        let trust_path = dir.join("trust.json");

        // This node's own network: it is the principal.
        let signing_key = ed25519_dalek::SigningKey::from_bytes(&[9; 32]);
        let peer_id = crate::p2p::secret_key(&signing_key).public().to_string();
        let node_id = crate::identity::NodeId::from_pubkey(&signing_key.verifying_key()).0;
        let principal = crate::admin_trust::AuthorityPrincipal::from_signing_key(
            node_id,
            peer_id,
            &signing_key,
        );
        let own_pubkey = principal.pubkey.clone();
        let own_trust = dir.join("own-trust.json");
        let trust = crate::admin_trust::AdminTrust::bootstrap_primary(
            &own_trust,
            "minha-rede",
            principal,
            &signing_key,
        )
        .unwrap();
        let document = trust.document();
        let own = config(serde_json::json!({
            "profile": "admin",
            "connection_key": "chave-da-minha-rede",
            "network": { "public_name": "Minha Rede", "visibility": "public", "public_stats": true },
            "blocked_nodes": ["alguem"],
            "network_chat_enabled": true,
        }));

        // Someone else's key is not this node's network: nothing is kept.
        assert!(!save_primary_at(&standby, &own, &document, "outra-chave").unwrap());
        assert!(save_primary_at(&standby, &own, &document, &own_pubkey).unwrap());
        // Moving on to a second foreign network must not overwrite it.
        let foreign = config(serde_json::json!({
            "profile": "worker",
            "connection_key": "chave-alheia",
            "network": { "public_name": "Rede Alheia" },
        }));
        assert!(!save_primary_at(&standby, &foreign, &document, &own_pubkey).unwrap());

        // Leaving: the foreign key is gone and the own network is back whole.
        let mut leaving = foreign;
        leaving.prepare_for_setup();
        assert!(leaving.connection_key.is_empty());
        assert!(restore_primary_at(&standby, &trust_path, &mut leaving).unwrap());
        assert_eq!(leaving.profile, crate::profile::NodeProfile::Admin);
        assert_eq!(leaving.connection_key, "chave-da-minha-rede");
        assert_eq!(leaving.network.public_name, "Minha Rede");
        assert_eq!(
            leaving.network.visibility,
            crate::config::NetworkVisibility::Public
        );
        assert!(leaving.network.public_stats);
        assert_eq!(leaving.blocked_nodes, vec!["alguem".to_string()]);
        assert!(leaving.network_chat_enabled);
        assert!(!leaving.setup_pending);
        let restored = crate::admin_trust::AdminTrust::load_or_empty(trust_path.clone());
        assert_eq!(restored.document().primary.pubkey, own_pubkey);

        // A member saved by the earlier release moves onto memberships.
        let mut member = config(serde_json::json!({
            "profile": "visitor",
            "connection_key": "chave-alheia",
            "network": { "public_name": "Rede Alheia" },
        }));
        let foreign_key = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let foreign_node = crate::identity::NodeId::from_pubkey(&foreign_key.verifying_key()).0;
        let foreign_principal = crate::admin_trust::AuthorityPrincipal::from_signing_key(
            foreign_node,
            crate::p2p::secret_key(&foreign_key).public().to_string(),
            &foreign_key,
        );
        let migrate_trust = dir.join("migrate-trust.json");
        let foreign_trust = crate::admin_trust::AdminTrust::bootstrap_primary(
            &migrate_trust,
            "rede-alheia",
            foreign_principal,
            &foreign_key,
        )
        .unwrap();
        let foreign_id = crate::memberships::NetworkId::of_document(&foreign_trust.document());
        let migrate_standby = dir.join("migrate-standby.json");
        assert!(save_primary_at(&migrate_standby, &own, &document, &own_pubkey).unwrap());
        assert!(
            migrate_into_memberships_at(&migrate_standby, &migrate_trust, &dir, &mut member)
                .unwrap()
        );
        assert_eq!(member.profile, crate::profile::NodeProfile::Admin);
        assert_eq!(member.connection_key, "chave-da-minha-rede");
        let remote = member.memberships.get(&foreign_id).expect("membership");
        assert_eq!(remote.role, crate::memberships::RemoteRole::Visitor);
        assert_eq!(remote.connection_key, "chave-alheia");
        assert_eq!(remote.display_name, "Rede Alheia");
        let moved = crate::memberships::membership_dir_in(&dir, &foreign_id).join("trust.json");
        assert!(moved.exists());
        let own_back = crate::admin_trust::AdminTrust::load_or_empty(migrate_trust.clone());
        assert_eq!(own_back.document().primary.pubkey, own_pubkey);
        // An admin is not a member anywhere: with its chain live, the stale
        // file only has to go (`true` makes the caller discard it) and the
        // config keeps no membership.
        let mut admin = config(serde_json::json!({ "profile": "admin" }));
        assert!(
            migrate_into_memberships_at(&migrate_standby, &migrate_trust, &dir, &mut admin)
                .unwrap()
        );
        assert!(admin.memberships.is_empty());
        // An admin whose leave stopped after removing the foreign chain gets
        // its own network back from the file.
        std::fs::remove_file(&migrate_trust).unwrap();
        let mut halfway = config(serde_json::json!({ "profile": "admin" }));
        assert!(
            migrate_into_memberships_at(&migrate_standby, &migrate_trust, &dir, &mut halfway)
                .unwrap()
        );
        assert_eq!(halfway.connection_key, "chave-da-minha-rede");
        assert_eq!(
            crate::admin_trust::AdminTrust::load_or_empty(migrate_trust.clone())
                .document()
                .primary
                .pubkey,
            own_pubkey
        );

        // With nothing in standby there is nothing to restore.
        let mut never = config(serde_json::json!({ "profile": "worker" }));
        assert!(!restore_primary_at(&dir.join("absent.json"), &trust_path, &mut never).unwrap());
        let _ = std::fs::remove_dir_all(dir);
    }
}
