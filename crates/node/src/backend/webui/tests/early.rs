#[cfg(test)]
mod delete_tests {
    use super::*;

    /// The Ollama store warning exists because deleting a blob from there leaves the
    /// manifest pointing at nothing - the store ends up broken, and it is not
    /// ours to fix.
    #[test]
    fn an_ollama_blob_is_recognised_by_its_layout() {
        let root = std::env::temp_dir().join(format!("pom-del-{}", std::process::id()));
        let blobs = root.join("blobs");
        std::fs::create_dir_all(&blobs).unwrap();
        std::fs::create_dir_all(root.join("manifests")).unwrap();
        let blob = blobs.join("sha256-abc");
        std::fs::write(&blob, b"GGUF").unwrap();

        assert!(is_ollama_blob(&blob));

        // A `blobs/` without a neighbouring `manifests/` is not the Ollama store -
        // LM Studio also has a folder with that name, and empty.
        let other = std::env::temp_dir().join(format!("pom-del2-{}", std::process::id()));
        std::fs::create_dir_all(other.join("blobs")).unwrap();
        let loose = other.join("blobs").join("sha256-xyz");
        std::fs::write(&loose, b"GGUF").unwrap();
        assert!(!is_ollama_blob(&loose));

        let slice = root.join("solto.gguf");
        std::fs::write(&slice, b"GGUF").unwrap();
        assert!(!is_ollama_blob(&slice));

        std::fs::remove_dir_all(&root).ok();
        std::fs::remove_dir_all(&other).ok();
    }
}

/// "Leave the network" on a machine's card.
#[cfg(test)]
mod leave_tests {
    use super::*;
    use crate::gateway::testkit::{body_of, peer, state_with};
    use axum::routing::post as axum_post;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A machine that serves `/api/ui/leave` and counts the requests.
    async fn fake_machine(status: StatusCode) -> (u16, Arc<AtomicU32>) {
        let hits = Arc::new(AtomicU32::new(0));
        let counter = hits.clone();
        let app = Router::new().route(
            "/api/ui/leave",
            axum_post(move || {
                let counter = counter.clone();
                async move {
                    counter.fetch_add(1, Ordering::SeqCst);
                    (status, Json(json!({ "detached": true })))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (port, hits)
    }

    /// A test state that **has** administrative authority. Relaying
    /// "leave the network" to another machine is an administrator's act; leaving alone is
    /// not, and that is why the abdication tests use the normal state.
    async fn admin_state_with(node_id: &str, peers: Vec<PeerInfo>) -> GatewayState {
        let state = state_with(node_id, peers).await;
        state.auth.write().await.profile = crate::profile::NodeProfile::Admin;
        state
    }

    /// A peer's card makes the local node relay: the panel only talks to its
    /// own node, and the one that shuts down is always the owner of that process.
    #[tokio::test]
    async fn leaving_for_a_peer_is_forwarded_to_that_peer() {
        let (port, hits) = fake_machine(StatusCode::OK).await;
        let state = admin_state_with("eu", vec![peer("outro", "ksia", port)]).await;

        let resp = leave_network(
            ConnectionAuth,
            State(state.clone()),
            Some(Json(LeaveRequest {
                node_id: Some("outro".into()),
            })),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(body_of(resp).await["node_id"], "outro");
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        // And this node stays in the network: the request was about the other machine.
        assert!(
            !state.network.is_detached(),
            "forwarding cannot turn off whoever forwarded"
        );
    }

    /// An absent body and the node's own `node_id` are the same thing: this node leaves. It is the
    /// path the "This node" menu and the Network screen always used.
    #[tokio::test]
    async fn leaving_without_a_target_still_detaches_this_node() {
        let state = state_with("eu", vec![]).await;
        let resp = leave_network(ConnectionAuth, State(state.clone()), None).await;
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(state.network.is_detached());

        let state = state_with("eu", vec![]).await;
        let _ = leave_network(
            ConnectionAuth,
            State(state.clone()),
            Some(Json(LeaveRequest {
                node_id: Some("eu".into()),
            })),
        )
        .await;
        assert!(state.network.is_detached());
    }

    /// A machine that does not answer is a refusal with a reason, not a false "left".
    #[tokio::test]
    async fn a_peer_that_refuses_is_not_reported_as_gone() {
        let (port, _) = fake_machine(StatusCode::INTERNAL_SERVER_ERROR).await;
        let state = admin_state_with("eu", vec![peer("outro", "ksia", port)]).await;

        let resp = leave_network(
            ConnectionAuth,
            State(state.clone()),
            Some(Json(LeaveRequest {
                node_id: Some("outro".into()),
            })),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        assert!(!state.network.is_detached());

        // A peer that does not even exist in the table does not become a success either.
        let resp = leave_network(
            ConnectionAuth,
            State(state.clone()),
            Some(Json(LeaveRequest {
                node_id: Some("fantasma".into()),
            })),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }

    /// Leaving is abdicating one's own post: `infer` and `node` shut down their
    /// own machine without anyone's permission. Only a target other than itself
    /// asks for authority.
    #[tokio::test]
    async fn any_profile_detaches_its_own_machine() {
        for profile in [
            crate::profile::NodeProfile::Visitor,
            crate::profile::NodeProfile::Worker,
        ] {
            let state = state_with("eu", vec![]).await;
            state.auth.write().await.profile = profile;
            assert!(
                state.runtime.config().await.is_none(),
                "the test starts without a model"
            );
            let resp = leave_network(ConnectionAuth, State(state.clone()), None).await;
            assert_eq!(resp.status(), StatusCode::OK, "perfil={profile}");
            assert!(state.network.is_detached(), "perfil={profile}");
            assert_eq!(
                state.runtime.status().await.state,
                crate::runtime::ServerState::Disabled,
                "leaving cannot depend on a Ready server, profile={profile}"
            );
        }
    }
}

#[cfg(test)]
mod catalog_under_tls_tests {
    use super::*;
    use crate::gateway::testkit::state_with;
    use crate::network::PeerInfo;

    /// Port 1, closed on purpose: what is asserted here is not that the call
    /// succeeded, but **which client** it went out through.
    fn peer_with_gateway(node_id: &str) -> PeerInfo {
        crate::gateway::testkit::peer(node_id, node_id, 1)
    }

    /// The deploy screen lists the slices by asking each peer, and those
    /// calls have to go out through the pinning client.
    ///
    /// This test exists because of a real defect: the control plane kept
    /// using the shared client without pinning after TLS came in, and with
    /// the policy on **every** peer query failed silently - the screen said
    /// "no machine in the cluster has slices of <model>" and there was no way to
    /// deploy anything. The per-peer cache only gains an entry when someone asked for a
    /// pinned client, so it is the proof that the right path was used.
    #[tokio::test]
    async fn cluster_models_talks_to_the_peers_through_the_pinned_client() {
        let _guard = crate::peer_client::GLOBAL_POLICY.lock();
        let state = state_with("eu", vec![peer_with_gateway("outro")]).await;
        state.peer_http.apply_cluster_policy(true);
        assert!(state.peer_http.cached_peers().is_empty());

        let _ = cluster_models(State(state.clone())).await;

        assert_eq!(
            state.peer_http.cached_peers(),
            vec!["outro".to_string()],
            "the catalog query went out through a client without pinning"
        );
        state.peer_http.apply_cluster_policy(false);
    }

    /// The same proof for the deploy screen's survey (`deploy::survey`),
    /// which is where the defect showed up for the operator.
    #[tokio::test]
    async fn the_machine_list_for_deploying_is_pinned_too() {
        let _guard = crate::peer_client::GLOBAL_POLICY.lock();
        let state = state_with("eu", vec![peer_with_gateway("outro")]).await;
        state.peer_http.apply_cluster_policy(true);

        let _ = crate::deploy::survey_for_tests(&state, "qwen35").await;

        // The node itself also enters: the survey asks its catalog
        // through the same HTTP route, and under TLS that also needs a verified
        // certificate. What matters is that the peer is there.
        assert!(
            state
                .peer_http
                .cached_peers()
                .contains(&"outro".to_string()),
            "the survey went out through a client without pinning: {:?}",
            state.peer_http.cached_peers()
        );
        state.peer_http.apply_cluster_policy(false);
    }
}

#[cfg(test)]
mod cluster_logs_settings_tests {
    use super::*;
    use crate::gateway::testkit::state_with;

    #[tokio::test]
    async fn a_regular_node_cannot_turn_logs_on() {
        let state = state_with("eu", vec![]).await;

        let response = save_cluster_logs(
            ConnectionAuth,
            State(state.clone()),
            Json(SaveClusterLogsRequest { logs_enabled: true }),
        )
        .await;

        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert!(!state.cluster_logs.enabled());
        assert!(!state.network.cluster_logs_enabled());
        assert!(!state.auth.read().await.cluster_logs_enabled);
    }

    #[tokio::test]
    async fn the_principal_turns_collection_on_and_off_without_the_logs_plugin() {
        let _guard = crate::peer_client::GLOBAL_POLICY.lock();
        let state = state_with("eu", vec![]).await;
        state.auth.write().await.profile = crate::profile::NodeProfile::Admin;

        // The cluster console lives in the core: collection needs no plugin.
        let response = save_cluster_logs(
            ConnectionAuth,
            State(state.clone()),
            Json(SaveClusterLogsRequest { logs_enabled: true }),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert!(state.cluster_logs.enabled());
        assert!(state.auth.read().await.cluster_logs_enabled);

        let response = save_cluster_logs(
            ConnectionAuth,
            State(state.clone()),
            Json(SaveClusterLogsRequest {
                logs_enabled: false,
            }),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert!(!state.cluster_logs.enabled());
        assert!(!state.network.cluster_logs_enabled());
        assert!(!state.auth.read().await.cluster_logs_enabled);
    }
}

#[cfg(test)]
mod network_chat_settings_tests {
    use super::*;
    use crate::gateway::testkit::{body_of, peer, state_with, state_with_secondary_admin};
    use axum::routing::post as axum_post;

    #[tokio::test]
    async fn principal_toggle_survives_the_next_authenticated_policy_cycle() {
        let _guard = crate::peer_client::GLOBAL_POLICY.lock();
        let state = state_with("eu", vec![]).await;
        state.auth.write().await.profile = crate::profile::NodeProfile::Admin;

        let response = save_network_chat(
            ConnectionAuth,
            State(state.clone()),
            Json(SaveNetworkChatRequest {
                network_chat_enabled: true,
            }),
        )
        .await;

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(body_of(response).await["network_chat_enabled"], true);
        assert!(state.auth.read().await.network_chat_enabled);
        assert!(state.network.network_chat_enabled());
        assert!(matches!(
            crate::network_chat_policy::adopt_or_keep(true, Ok(true)),
            crate::network_chat_policy::PolicyOutcome::Unchanged
        ));
    }

    #[tokio::test]
    async fn secondary_admin_forwards_the_toggle_to_the_principal() {
        let app = Router::new().route(
            "/api/ui/network/chat",
            axum_post(|| async { Json(json!({ "network_chat_enabled": true })) }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let primary_key = ed25519_dalek::SigningKey::from_bytes(&[8; 32]);
        let mut primary = peer("primary", "primary", port);
        primary.endpoint_id = Some("peer-primary".into());
        primary.pubkey = hex::encode(primary_key.verifying_key().as_bytes());
        let state = state_with_secondary_admin("secondary", vec![primary]).await;

        let response = save_network_chat(
            ConnectionAuth,
            State(state.clone()),
            Json(SaveNetworkChatRequest {
                network_chat_enabled: true,
            }),
        )
        .await;

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(body_of(response).await["network_chat_enabled"], true);
        assert!(
            !state.auth.read().await.network_chat_enabled,
            "the secondary does not write the policy locally"
        );
    }
}

#[cfg(test)]
mod advertise_addr_tests {
    use super::*;
    use crate::gateway::testkit::{body_of, state_with};

    /// The response already carries the effective value, so the screen confirms the
    /// effect without a second round trip - it is the very reason this field exists
    /// in the response.
    #[tokio::test]
    async fn pinning_an_address_takes_effect_immediately_and_live() {
        let state = state_with("eu", vec![]).await;

        let resp = save_advertise_addr(
            ConnectionAuth,
            State(state.clone()),
            Json(SaveAdvertiseAddrRequest {
                advertise_addr: "203.0.113.9:42777".into(),
                advertise_only: None,
            }),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);

        let body = body_of(resp).await;
        assert_eq!(body["advertise_addr"], "203.0.113.9:42777");
        assert_eq!(body["effective_address"], "203.0.113.9:42777");

        // Live: the same `Network` already announces the new value, without a restart.
        assert_eq!(state.network.announce_addr(), "203.0.113.9:42777");
        // And persisted: re-reading the config on disk sees the same value.
        assert_eq!(
            state.auth.read().await.advertise_addr.as_deref(),
            Some("203.0.113.9:42777")
        );
    }

    /// An empty string clears the pin, same convention as `SavePathsRequest.shard_dir`.
    #[tokio::test]
    async fn an_empty_value_clears_the_pin() {
        let state = state_with("eu", vec![]).await;
        state.network.set_advertise_addr(Some("203.0.113.9:42777"));

        let resp = save_advertise_addr(
            ConnectionAuth,
            State(state.clone()),
            Json(SaveAdvertiseAddrRequest {
                advertise_addr: "".into(),
                advertise_only: None,
            }),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(state.auth.read().await.advertise_addr, None);
    }

    /// A value with no recognizable form is refused, not stored broken -
    /// same spirit as `check_dir` for model folders.
    #[tokio::test]
    async fn a_malformed_value_is_rejected_not_saved() {
        let state = state_with("eu", vec![]).await;

        let resp = save_advertise_addr(
            ConnectionAuth,
            State(state.clone()),
            Json(SaveAdvertiseAddrRequest {
                advertise_addr: "[not-a-valid-ipv6]".into(),
                advertise_only: None,
            }),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        assert_eq!(state.auth.read().await.advertise_addr, None);
    }
}

#[cfg(test)]
mod transport_tests {
    use super::*;
    use crate::gateway::testkit::{body_of, state_with};

    /// Turning iroh off is the direction every consumer of the mode follows
    /// live: the gate holds, the announce round takes the direct path, the
    /// record stops being republished. The switch saves and applies it in one
    /// call, and the answer says so (spec 2026-11-15).
    #[tokio::test]
    async fn turning_iroh_off_saves_the_mode_and_holds_the_relays_at_once() {
        let state = state_with("eu", vec![]).await;

        let resp = save_transport(
            ConnectionAuth,
            State(state.clone()),
            Json(SaveTransportRequest { no_iroh: true }),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
        let body = body_of(resp).await;
        assert_eq!(body["no_iroh"], true);
        assert_eq!(body["live"], true);
        assert_eq!(body["restart_needed"], false);

        // Live: the network and the gate hold the mode now, without a restart.
        assert!(state.network.is_direct_only());
        assert!(state.network.relay_gate().status().direct_only);
        // Persisted: the next start reads the same mode off the config file.
        assert!(state.auth.read().await.no_iroh);
    }

    /// Turning iroh back on cannot be applied to a run whose endpoint was built
    /// without the gossip subscription: the switch saves the intent and the
    /// view says it waits for the restart, instead of leaving the node
    /// announcing into silence.
    #[tokio::test]
    async fn saving_a_reenable_waits_for_the_restart_it_needs() {
        let state = state_with("eu", vec![]).await;
        state.network.set_direct_only(true);
        state.network.relay_gate().set_direct_only(true);

        let resp = save_transport(
            ConnectionAuth,
            State(state.clone()),
            Json(SaveTransportRequest { no_iroh: false }),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
        let body = body_of(resp).await;
        assert_eq!(body["no_iroh"], false);
        assert_eq!(body["live"], true);
        assert_eq!(body["restart_needed"], true);

        // The run keeps the mode it started with; only the file changed.
        assert!(state.network.is_direct_only());
        assert!(!state.auth.read().await.no_iroh);
    }

    /// The startup refuses the pair iroh-off + relaying for any network, so the
    /// routes refuse saving it too: otherwise the screen would write a file the
    /// next start cannot boot.
    #[tokio::test]
    async fn the_transport_and_relaying_for_any_network_refuse_each_other() {
        let state = state_with("eu", vec![]).await;
        {
            let mut cfg = state.auth.write().await;
            cfg.relay.everyone = true;
            cfg.save().expect("save relay option");
        }

        let resp = save_transport(
            ConnectionAuth,
            State(state.clone()),
            Json(SaveTransportRequest { no_iroh: true }),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        assert!(!state.network.is_direct_only());
        assert!(!state.auth.read().await.no_iroh);

        // The other direction: with the mode live, the relay route refuses the
        // option that contradicts it.
        state.auth.write().await.relay.everyone = false;
        let resp = save_transport(
            ConnectionAuth,
            State(state.clone()),
            Json(SaveTransportRequest { no_iroh: true }),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(state.network.is_direct_only());

        let resp = save_relay(
            ConnectionAuth,
            State(state.clone()),
            Json(crate::config::RelayConfig {
                everyone: true,
                ..Default::default()
            }),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        assert!(!state.auth.read().await.relay.everyone);
    }

    /// The read side answers what the switch shows: the saved value, what this
    /// run is doing, and the divergence the command line leaves behind.
    #[tokio::test]
    async fn the_transport_view_separates_the_saved_mode_from_the_live_one() {
        let mut state = state_with("eu", vec![]).await;
        state.restart_needed = true;

        let body = body_of(get_transport(ConnectionAuth, State(state.clone())).await).await;
        assert_eq!(body["no_iroh"], false);
        assert_eq!(body["live"], false);
        // The flag holds iroh off while the file says on: the screen must say
        // the saved value only takes effect once the flag is gone.
        assert_eq!(body["restart_needed"], true);
    }
}

#[cfg(test)]
mod leave_membership_tests {
    use super::*;
    use crate::gateway::testkit::{body_of, state_with};
    use crate::memberships::{NetworkId, RemoteMembership, RemoteRole};

    fn membership(id: &str, name: &str) -> RemoteMembership {
        RemoteMembership {
            network_id: NetworkId::new(id),
            display_name: name.into(),
            role: RemoteRole::Visitor,
            connection_key: "k".into(),
            network: Default::default(),
            bootstrap_nodes: vec![],
            relay_peers: vec![],
            delegated: false,
            quotas: Default::default(),
            joined_at: 0,
            inference_port: None,
            validator: false,
        }
    }

    #[tokio::test]
    async fn leaving_a_remote_membership_keeps_the_own_network_and_the_others() {
        let state = state_with("me", vec![]).await;
        {
            let mut config = state.auth.write().await;
            config.memberships.remote.push(membership("bbbb", "B"));
            config.memberships.remote.push(membership("cccc", "C"));
        }
        let resp = leave_membership(&state, "B").await;
        assert_eq!(resp.status(), StatusCode::OK);
        let body = body_of(resp).await;
        assert_eq!(body["restart"], false);
        assert_eq!(body["network_id"], "bbbb");
        let config = state.auth.read().await.clone();
        assert_eq!(config.memberships.remote.len(), 1);
        assert_eq!(config.memberships.remote[0].network_id.as_str(), "cccc");
        // Saved, not only in memory.
        let saved: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(config.saved_at.as_ref().unwrap()).unwrap(),
        )
        .unwrap();
        assert_eq!(saved["memberships"]["remote"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn the_own_network_and_a_stranger_cannot_be_left_as_memberships() {
        let state = state_with("me", vec![]).await;
        let own = NetworkId::of_document(&state.admin_trust.document());
        let resp = leave_membership(&state, own.as_str()).await;
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        assert_eq!(body_of(resp).await["reason"], "own_network");
        let resp = leave_membership(&state, "nobody").await;
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        assert_eq!(body_of(resp).await["reason"], "not_a_member");
    }

    #[tokio::test]
    async fn a_ban_signed_in_b_lands_in_bs_chain_and_ends_only_b() {
        let state = state_with("me", vec![]).await;
        {
            let mut config = state.auth.write().await;
            config.memberships.remote.push(membership("bbbb", "B"));
            config.memberships.remote.push(membership("cccc", "C"));
        }
        // Not the testkit's key [7; 32]: that one is the own network's.
        let key = ed25519_dalek::SigningKey::from_bytes(&[17; 32]);
        let principal = crate::network_authority::AuthorityPrincipal::from_signing_key("pb", "eb", &key);
        let b_trust =
            crate::network_authority::NetworkAuthority::bootstrap_primary_in_memory(principal.clone(), &key)
                .unwrap();
        let ban = crate::membership::revoke(&key, &principal, &b_trust.document(), "me", 100).unwrap();
        let added = b_trust.merge_revocations(vec![ban.clone()]);
        // Revoked at 100: a ban for a membership joined before it...
        assert!(bans_node(&added, "me", 50));
        assert!(!bans_node(&added, "someone-else", 50));
        // ...and the old ban an approval undid for one joined after it.
        assert!(!bans_node(&added, "me", 150));
        // B's admin signs nothing the own network accepts.
        assert!(state.admin_trust.merge_revocations(vec![ban]).is_empty());

        let resp = end_membership(&state, &NetworkId::new("bbbb"), false).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let config = state.auth.read().await;
        assert_eq!(config.memberships.remote.len(), 1);
        assert_eq!(config.memberships.remote[0].network_id.as_str(), "cccc");
    }

    /// A network `b-net` with its principal's key, the chain, and an expiry of
    /// `sub` at `revoked_at`, as `spawn_visitor_expiry` signs it.
    fn expired_in_b(
        sub: &str,
        revoked_at: i64,
    ) -> (crate::network_authority::NetworkAuthority, crate::membership::Revocation) {
        let key = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let principal = crate::network_authority::AuthorityPrincipal::from_signing_key("pb", "eb", &key);
        let trust =
            crate::network_authority::NetworkAuthority::bootstrap_primary_in_memory(principal.clone(), &key)
                .unwrap();
        let expiry = crate::membership::revoke_for(
            &key,
            &principal,
            &trust.document(),
            sub,
            revoked_at,
            Some(crate::membership::REASON_EXPIRED),
        )
        .unwrap();
        (trust, expiry)
    }

    /// The principal's answer to a `ClaimKey` carries the revocations that name
    /// the caller, and nobody else's: it is how a visitor that expired while it
    /// was away learns it, since the admins no longer count it as a peer.
    #[test]
    fn a_claim_key_answer_carries_only_the_callers_revocations() {
        let (trust, mine) = expired_in_b("me", 100);
        let key = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let principal = crate::network_authority::AuthorityPrincipal::from_signing_key("pb", "eb", &key);
        let other =
            crate::membership::revoke(&key, &principal, &trust.document(), "someone-else", 100).unwrap();
        trust.merge_revocations(vec![mine.clone(), other]);

        assert_eq!(crate::discovery::revocations_naming(&trust, "me"), vec![mine]);
        assert!(crate::discovery::revocations_naming(&trust, "nobody").is_empty());
    }

    /// The field is optional on the wire: an older principal's answer, which
    /// has none, still reads, and an answer without revocations says nothing.
    #[test]
    fn a_lobby_answer_without_revocations_stays_as_older_nodes_wrote_it() {
        let older: crate::network_lobby::LobbyResponse =
            serde_json::from_str(r#"{"accepted":true,"node_id":"me"}"#).unwrap();
        assert!(older.revocations.is_empty());
        let written = serde_json::to_value(&older).unwrap();
        assert!(written.get("revocations").is_none(), "{written}");

        let (_, expiry) = expired_in_b("me", 100);
        let answer = crate::network_lobby::LobbyResponse {
            accepted: true,
            revocations: vec![expiry.clone()],
            ..Default::default()
        };
        let read: crate::network_lobby::LobbyResponse =
            serde_json::from_str(&serde_json::to_string(&answer).unwrap()).unwrap();
        assert_eq!(read.revocations, vec![expiry]);
    }

    /// An expiry heard from the principal ends that membership alone and
    /// leaves the operator an `expired` notice - the stuck state a visitor
    /// that expired offline was left in: still listed as a member, refused by
    /// the admins, and refused again when it asked to join.
    #[tokio::test]
    async fn an_expiry_heard_from_the_principal_ends_the_membership_with_a_notice() {
        let state = state_with("me", vec![]).await;
        {
            let mut config = state.auth.write().await;
            let mut b = membership("bbbb", "B");
            b.joined_at = 50;
            config.memberships.remote.push(b);
            config.memberships.remote.push(membership("cccc", "C"));
        }
        let (trust, expiry) = expired_in_b("me", 100);

        settle_remote_revocations(&state, &NetworkId::new("bbbb"), &state.network, &trust, vec![expiry])
            .await;

        let config = state.auth.read().await;
        assert_eq!(config.memberships.remote.len(), 1);
        assert_eq!(config.memberships.remote[0].network_id.as_str(), "cccc");
        assert_eq!(config.memberships.ended.len(), 1);
        assert_eq!(config.memberships.ended[0].network_id.as_str(), "bbbb");
        assert_eq!(config.memberships.ended[0].name, "B");
        assert_eq!(config.memberships.ended[0].reason, "expired");
        drop(config);

        // The operator reads it in that network's timeline, newest first.
        let resp = crate::network_journal::list(
            ConnectionAuth,
            State(state.clone()),
            axum::extract::Path("bbbb".to_string()),
            Query(Default::default()),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
        let body = crate::gateway::testkit::body_of(resp).await;
        let kinds: Vec<&str> = body["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["kind"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, vec!["membership.ended", "revocation.self"]);
        assert_eq!(body["entries"][0]["level"], "error");
        assert_eq!(body["entries"][0]["detail"]["reason"], "expired");
        assert!(body["entries"][1]["summary"]
            .as_str()
            .unwrap()
            .contains("visitor approval expired"));
        // Another network's timeline does not see it.
        let other = crate::network_journal::read(&state.database, "cccc", &Default::default()).unwrap();
        assert!(other.is_empty());
    }

    /// An expiry older than the membership is the one a later approval
    /// already undid: rejoining after an expiry must not end the new
    /// membership when the principal answers with the old entry.
    #[tokio::test]
    async fn an_expiry_older_than_the_membership_is_ignored() {
        let state = state_with("me", vec![]).await;
        {
            let mut config = state.auth.write().await;
            let mut b = membership("bbbb", "B");
            b.joined_at = 150;
            config.memberships.remote.push(b);
        }
        let (trust, expiry) = expired_in_b("me", 100);

        settle_remote_revocations(&state, &NetworkId::new("bbbb"), &state.network, &trust, vec![expiry])
            .await;

        let config = state.auth.read().await;
        assert_eq!(config.memberships.remote.len(), 1);
        assert!(config.memberships.ended.is_empty());
    }
}

#[cfg(test)]
mod membership_chat_tests {
    use super::*;
    use crate::gateway::testkit::{body_of, state_with};

    #[tokio::test]
    async fn a_chat_of_a_network_this_node_is_not_in_is_refused() {
        let state = state_with("me", vec![]).await;
        let resp = network_chat_snapshot(
            ConnectionAuth,
            State(state),
            Query(serde_json::from_value(json!({ "network_id": "nowhere" })).unwrap()),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        assert_eq!(body_of(resp).await["reason"], "not_a_member");
    }

    #[tokio::test]
    async fn a_membership_chat_keeps_its_messages_apart_from_the_own_one() {
        let state = state_with("me", vec![]).await;
        let dir = std::env::temp_dir().join(format!("pom-membership-chat-{}", uuid::Uuid::new_v4().simple()));
        let database = Arc::new(crate::db::PomDb::open(dir.join("chat.db")).unwrap());
        let id = crate::memberships::NetworkId::new(format!("chat-test-{}", uuid::Uuid::new_v4().simple()));
        let auth = Arc::new(tokio::sync::RwLock::new(state.auth.read().await.clone()));
        let chat = crate::network_chat::insert_remote_chat_for_test(&id, database, auth);
        let action = crate::network_chat::ChatAction::Text {
            message_id: "m-b-1".into(),
            room_id: crate::network_chat::NETWORK_CHAT_ROOM.into(),
            sender_node_id: "someone-in-b".into(),
            recipient_node_id: None,
            text: "hello from B".into(),
            sent_at: chrono::Utc::now(),
        };
        assert!(chat.accept(action).unwrap());
        // The writer thread persists in the background.
        let mut kept = Vec::new();
        for _ in 0..50 {
            kept = chat.history(crate::network_chat::NETWORK_CHAT_ROOM, 10).unwrap();
            if !kept.is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_eq!(kept.len(), 1);
        let own = state
            .network_chat
            .history(crate::network_chat::NETWORK_CHAT_ROOM, 10)
            .unwrap();
        assert!(own.iter().all(|message| message.message_id != "m-b-1"));
        assert!(crate::network_chat::remote_chat(&id).is_some());
        crate::network_chat::stop_membership_chat(&id);
        assert!(crate::network_chat::remote_chat(&id).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
