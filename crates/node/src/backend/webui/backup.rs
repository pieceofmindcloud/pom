//! Machine backup and restore routes (`crate::machine_backup` holds the
//! format). Both are `LocalOnly`: they belong to whoever operates this
//! machine, never to another node.

use super::*;

/// `local_settings` key of the last backup: when it was made and the
/// network database's digest then, which tells whether it went stale.
const LAST_BACKUP: &str = "machine_backup.last";

/// The largest backup file a restore takes: the network database inside is
/// small (signed rows), so this is generous.
pub(super) const MAX_RESTORE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LastBackup {
    at: i64,
    digest: String,
}

/// `NodeInfo.backup`: when this machine was last backed up and whether the
/// admin roster, card, admission list or settings changed since.
pub(crate) fn backup_status(state: &GatewayState) -> serde_json::Value {
    let last = state
        .database
        .local_setting_json(LAST_BACKUP)
        .ok()
        .flatten()
        .and_then(|value| serde_json::from_str::<LastBackup>(&value).ok());
    let Some(last) = last else {
        return json!({ "last_at": null, "stale": false });
    };
    let stale = state
        .network_chat
        .shared()
        .and_then(|store| store.db().digest().ok())
        .is_some_and(|digest| digest != last.digest);
    json!({ "last_at": last.at, "stale": stale })
}

fn refusal(status: StatusCode, reason: &str, message: &str) -> Response {
    (status, Json(json!({ "reason": reason, "error": message }))).into_response()
}

#[derive(Deserialize)]
pub(super) struct BackupRequest {
    passphrase: String,
    password: String,
}

/// `POST /api/ui/machine/backup`: the sealed file, as a download. The panel
/// password is asked again: the session cookie alone must not be enough to
/// take the machine's identity away.
pub(super) async fn make_backup(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    Json(req): Json<BackupRequest>,
) -> Response {
    if !crate::machine_backup::passphrase_is_long_enough(&req.passphrase) {
        return refusal(
            StatusCode::BAD_REQUEST,
            "passphrase_too_short",
            "the passphrase needs at least 12 characters",
        );
    }
    let (hash, connection_key, machine_name, network) = {
        let cfg = state.auth.read().await;
        (
            cfg.admin_access_token.clone(),
            cfg.connection_key.clone(),
            cfg.node_name.clone(),
            cfg.network.clone(),
        )
    };
    let Some(hash) = hash else {
        return refusal(StatusCode::CONFLICT, "password_not_set", "set a panel password first");
    };
    let password = req.password;
    let verified = tokio::task::spawn_blocking(move || crate::auth::verify_admin_password(&hash, &password))
        .await
        .unwrap_or(false);
    if !verified {
        return refusal(StatusCode::FORBIDDEN, "password_wrong", "the panel password is wrong");
    }
    let Some(store) = state.network_chat.shared() else {
        return refusal(
            StatusCode::CONFLICT,
            "network_not_ready",
            "this machine's network database is not open yet",
        );
    };
    let document = state.admin_trust.document();
    if document.key.0 != state.authority_principal.pubkey {
        return refusal(
            StatusCode::CONFLICT,
            "network_not_ready",
            "this machine's own network is not founded yet",
        );
    }
    let (db, digest) = match store.db().snapshot().and_then(|db| Ok((db, store.db().digest()?))) {
        Ok(taken) => taken,
        Err(error) => {
            warn!("machine backup: {error:#}");
            return refusal(StatusCode::INTERNAL_SERVER_ERROR, "backup_failed", "could not copy the network database");
        }
    };
    use base64::Engine as _;
    let now = chrono::Utc::now().timestamp();
    let payload = crate::machine_backup::BackupPayload {
        node_key: hex::encode(state.authority_signing_key.to_bytes()),
        authority: document,
        network_db: base64::engine::general_purpose::STANDARD.encode(db),
        connection_key,
        machine_name,
        network,
        made_at: now,
    };
    let passphrase = req.passphrase;
    let sealed = tokio::task::spawn_blocking(move || {
        crate::machine_backup::seal(&payload, &passphrase, crate::machine_backup::KdfCost::DEFAULT)
    })
    .await;
    let sealed = match sealed {
        Ok(Ok(sealed)) => sealed,
        _ => return refusal(StatusCode::INTERNAL_SERVER_ERROR, "backup_failed", "could not seal the backup"),
    };
    if let Err(error) = state
        .database
        .save_local_setting(LAST_BACKUP, &LastBackup { at: now, digest })
    {
        warn!("could not record the machine backup's date: {error:#}");
    }
    info!("machine backup made from the interface");
    let body = serde_json::to_vec_pretty(&sealed).expect("backup JSON");
    (
        [
            (axum::http::header::CONTENT_TYPE, "application/json".to_string()),
            (
                axum::http::header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{}\"", crate::machine_backup::file_name()),
            ),
        ],
        body,
    )
        .into_response()
}

#[derive(Deserialize)]
pub(super) struct RestoreRequest {
    /// The backup file's content.
    backup: serde_json::Value,
    passphrase: String,
}

/// Whether this machine is still new: on the first run wizard's first
/// screen, before it named itself. That is the only time a restore may
/// replace its key and network.
fn restore_is_open(first_run_guide: Option<&Vec<String>>) -> bool {
    first_run_guide.is_some_and(|done| !done.iter().any(|step| step == "names"))
}

/// `POST /api/ui/machine/restore`: puts a backup in place of this new
/// machine's key and network, then restarts as the restored machine. Only
/// from this machine's own screen (the socket's address, never a header) and
/// only on the first run wizard's first screen.
pub(super) async fn restore_backup(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    peer: Option<axum::Extension<crate::serve::PeerAddr>>,
    Json(req): Json<RestoreRequest>,
) -> Response {
    if !peer.is_some_and(|peer| crate::auth::is_loopback_addr(peer.0 .0)) {
        return refusal(
            StatusCode::FORBIDDEN,
            "not_loopback",
            "a backup is restored from this machine's own screen",
        );
    }
    if !restore_is_open(state.auth.read().await.first_run_guide.as_ref()) {
        return refusal(
            StatusCode::CONFLICT,
            "restore_closed",
            "a backup is restored only on a new machine, before it is named",
        );
    }
    let unreadable = || {
        refusal(
            StatusCode::BAD_REQUEST,
            "backup_unreadable",
            "the backup could not be opened: wrong passphrase or damaged file",
        )
    };
    let Ok(sealed) = serde_json::from_value::<crate::machine_backup::SealedBackup>(req.backup) else {
        return unreadable();
    };
    let passphrase = req.passphrase;
    let opened = tokio::task::spawn_blocking(move || crate::machine_backup::open(&sealed, &passphrase)).await;
    let Ok(Ok(payload)) = opened else {
        return unreadable();
    };
    if crate::machine_backup::signing_key_of(&payload).is_err() {
        return unreadable();
    }

    let previous_net = state.admin_trust.network_id();
    let targets = crate::machine_backup::RestoreTargets::live();
    let now = chrono::Utc::now().timestamp();
    let restored = match crate::machine_backup::write_restored(&payload, &targets, now) {
        Ok(restored) => restored,
        Err(error) => {
            warn!("machine restore: {error:#}");
            return refusal(StatusCode::INTERNAL_SERVER_ERROR, "restore_failed", "could not write the restored machine");
        }
    };
    let net = restored.net();
    {
        let mut cfg = state.auth.write().await;
        cfg.connection_key = payload.connection_key.clone();
        cfg.node_name = payload.machine_name.clone();
        cfg.network = payload.network.clone();
        // A restored machine is not new: the guide does not come back.
        cfg.first_run_guide = None;
        if let Err(error) = cfg.save() {
            warn!("machine restore: could not write the configuration: {error:#}");
            return refusal(StatusCode::INTERNAL_SERVER_ERROR, "restore_failed", "could not write the configuration");
        }
    }
    if let Err(error) = state.database.save_network_settings(&payload.network) {
        warn!("machine restore: could not save the network details: {error:#}");
    }
    // The network this machine founded at its first start is replaced: its
    // database goes with it.
    if let Some(previous) = previous_net.filter(|previous| *previous != net) {
        let path = crate::config::network_db_path(&previous);
        for suffix in ["", "-wal", "-shm"] {
            let mut file = path.clone().into_os_string();
            file.push(suffix);
            let _ = std::fs::remove_file(std::path::PathBuf::from(file));
        }
    }
    info!(network = %net.0, "machine restored from a backup; restarting as it");
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(800)).await;
        let error = crate::respawn::respawn_self();
        tracing::error!("respawn failed after the restore, the node stays up: {error}");
    });
    Json(json!({ "restored": true, "restart": true, "network_id": net.0 })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restore_is_open_only_before_the_machine_is_named() {
        assert!(restore_is_open(Some(&Vec::new())));
        assert!(!restore_is_open(Some(&vec!["names".to_string()])));
        assert!(!restore_is_open(None));
    }

    use crate::gateway::testkit;
    use tower::ServiceExt;

    async fn app_with(first_run_guide: Option<Vec<String>>) -> (axum::Router, GatewayState) {
        let state = testkit::state_with("eu", vec![]).await;
        {
            let mut cfg = state.auth.write().await;
            cfg.connection_key = "cluster-secret".into();
            cfg.first_run_guide = first_run_guide;
            cfg.admin_access_token = Some(crate::auth::hash_admin_password("right password").unwrap());
        }
        let app = axum::Router::new()
            .route("/api/ui/machine/backup", axum::routing::post(make_backup))
            .route("/api/ui/machine/restore", axum::routing::post(restore_backup))
            .with_state(state.clone());
        (app, state)
    }

    async fn post(app: &axum::Router, path: &str, from: &str, body: serde_json::Value) -> (StatusCode, serde_json::Value) {
        let mut request = axum::http::Request::builder()
            .method("POST")
            .uri(path)
            .header("authorization", "Bearer cluster-secret")
            .header("content-type", "application/json")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap();
        request
            .extensions_mut()
            .insert(crate::serve::PeerAddr(from.parse().unwrap()));
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        (status, testkit::body_of(response).await)
    }

    #[tokio::test]
    async fn a_restore_is_refused_from_another_machine_or_once_named() {
        let (app, _) = app_with(Some(Vec::new())).await;
        let body = json!({ "backup": {}, "passphrase": "x" });
        let (status, answer) = post(&app, "/api/ui/machine/restore", "192.0.2.7:1234", body.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(answer["reason"], "not_loopback");

        let (app, _) = app_with(Some(vec!["names".into()])).await;
        let (status, answer) = post(&app, "/api/ui/machine/restore", "127.0.0.1:1234", body).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(answer["reason"], "restore_closed");
    }

    #[tokio::test]
    async fn a_wrong_passphrase_or_a_damaged_file_answer_the_same() {
        let (app, _) = app_with(Some(Vec::new())).await;
        let key = ed25519_dalek::SigningKey::from_bytes(&[3u8; 32]);
        let mut authority = crate::network_authority::AuthorityDocument::new(
            crate::network_authority::NetworkKey::of_signing_key(&key),
        );
        authority.card = Some(
            crate::network_authority::sign_card(&key, 1, crate::network_authority::test_card_fields("Lab"), 0).unwrap(),
        );
        let payload = crate::machine_backup::BackupPayload {
            node_key: hex::encode(key.to_bytes()),
            authority,
            network_db: String::new(),
            connection_key: "k".into(),
            machine_name: None,
            network: crate::config::NetworkSettings::default(),
            made_at: 0,
        };
        let sealed = crate::machine_backup::seal(
            &payload,
            "the right passphrase",
            crate::machine_backup::KdfCost { m: 64, t: 1, p: 1 },
        )
        .unwrap();
        let wrong = json!({ "backup": sealed, "passphrase": "the wrong passphrase" });
        let (status, answer) = post(&app, "/api/ui/machine/restore", "127.0.0.1:1234", wrong).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(answer["reason"], "backup_unreadable");

        let damaged = json!({ "backup": { "version": 1 }, "passphrase": "the right passphrase" });
        let (status, answer) = post(&app, "/api/ui/machine/restore", "127.0.0.1:1234", damaged).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(answer["reason"], "backup_unreadable");
    }

    #[tokio::test]
    async fn a_backup_asks_the_panel_password_and_a_long_passphrase() {
        let (app, _) = app_with(None).await;
        let (status, answer) = post(
            &app,
            "/api/ui/machine/backup",
            "127.0.0.1:1234",
            json!({ "passphrase": "short", "password": "right password" }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(answer["reason"], "passphrase_too_short");

        let (status, answer) = post(
            &app,
            "/api/ui/machine/backup",
            "127.0.0.1:1234",
            json!({ "passphrase": "a long passphrase", "password": "wrong password" }),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(answer["reason"], "password_wrong");
    }

    #[tokio::test]
    async fn a_backup_holds_this_machine_and_records_its_date() {
        let (app, state) = app_with(None).await;
        assert_eq!(backup_status(&state)["last_at"], serde_json::Value::Null);
        let (status, file) = post(
            &app,
            "/api/ui/machine/backup",
            "127.0.0.1:1234",
            json!({ "passphrase": "a long passphrase", "password": "right password" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{file}");
        let sealed: crate::machine_backup::SealedBackup = serde_json::from_value(file).unwrap();
        let payload = crate::machine_backup::open(&sealed, "a long passphrase").unwrap();
        assert_eq!(payload.connection_key, "cluster-secret");
        assert_eq!(payload.authority, state.admin_trust.document());
        crate::machine_backup::signing_key_of(&payload).unwrap();

        let status = backup_status(&state);
        assert!(status["last_at"].is_i64());
        assert_eq!(status["stale"], false);
    }
}
