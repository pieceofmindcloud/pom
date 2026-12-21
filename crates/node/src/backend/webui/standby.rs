//! The standby file of earlier releases, read once to migrate (spec
//! 2026-11-28, plan tasks 1.3 and 3.4).
//!
//! Before multi-network membership, joining another network put the own
//! network in **standby**: its trust root and its network block of the
//! config in one owner-only file, restored on leave. The own network is now
//! always on, and since the network key identity (2026-12-20) it is this
//! machine's key: [`migrate_into_memberships`] brings the own network's
//! settings back from a file an earlier release left, and the network this
//! machine was a member of is joined again from the Networks screen (its
//! trust chain is not read any more). [`discard`] removes the file once the
//! migrated config is saved.

use super::*;

/// The part of the config that belongs to the own network rather than to
/// the machine. The trust root the file also carried is not read.
#[derive(Serialize, Deserialize)]
struct PrimarySnapshot {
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

/// Brings the own network back into the top-level config from a standby
/// file. Returns `true` when `config` changed; the caller saves it and only
/// then calls [`discard`], so a crash in between runs the migration again.
pub(crate) fn migrate_into_memberships(config: &mut crate::config::Config) -> anyhow::Result<bool> {
    migrate_at(&standby_path(), config)
}

fn migrate_at(path: &std::path::Path, config: &mut crate::config::Config) -> anyhow::Result<bool> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ok(false);
    };
    let snapshot: PrimarySnapshot =
        serde_json::from_str(&text).with_context(|| format!("read {}", path.display()))?;
    if crate::memberships::RemoteRole::from_profile(config.profile).is_some() {
        warn!(
            "the network this machine was a member of is not kept across the network key \
             identity change: join it again from the Networks screen"
        );
    }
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
    config.admin_delegated = false;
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

    #[test]
    fn a_standby_file_brings_the_own_network_back_and_drops_the_old_membership() {
        let dir = std::env::temp_dir().join(format!("pom-standby-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let standby = dir.join("standby.json");
        std::fs::write(
            &standby,
            serde_json::to_vec(&serde_json::json!({
                "trust_document": "{\"anchor\": \"from an earlier release\"}",
                "profile": "admin",
                "connection_key": "own-key",
                "network": { "public_name": "home" },
            }))
            .unwrap(),
        )
        .unwrap();
        let mut config: crate::config::Config = serde_json::from_value(serde_json::json!({
            "profile": "worker",
            "connection_key": "their-key",
            "network": { "public_name": "theirs" },
        }))
        .unwrap();

        assert!(migrate_at(&standby, &mut config).unwrap());
        assert_eq!(config.profile, crate::profile::NodeProfile::Admin);
        assert_eq!(config.connection_key, "own-key");
        assert_eq!(config.network.public_name, "home");
        assert!(config.memberships.remote.is_empty());
        assert!(!migrate_at(&dir.join("absent.json"), &mut config).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
