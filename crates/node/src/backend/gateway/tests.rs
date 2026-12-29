#[cfg(test)]
use super::*;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tower::ServiceExt;

    async fn inference_auth_probe(_: crate::auth::ApiKeyAuth) -> StatusCode {
        StatusCode::OK
    }

    #[tokio::test]
    async fn inference_routes_are_api_key_only_for_generate_and_v1() {
        let state = testkit::state_with("connection-secret", vec![]).await;
        state
            .database
            .insert_api_key(&crate::config::ApiKey {
                id: "ui-key".into(),
                key_hash: crate::auth::api_key_hash("sk-active"),
                key_hint: String::new(),
                label: "pom-eu".into(),
                node_id: "eu".into(),
                origin_node_id: "eu".into(),
                active: true,
                created_at: "2026-09-07T00:00:00Z".into(),
                user_id: String::new(),
                plugin_tools: false,
                engine_scopes: Vec::new(),
            })
            .unwrap();
        let app = Router::new()
            .route("/api/generate", post(inference_auth_probe))
            .route("/v1/models", get(inference_auth_probe))
            .route("/v1/chat/completions", post(inference_auth_probe))
            .route("/v1/completions", post(inference_auth_probe))
            .route("/v1/messages", post(inference_auth_probe))
            .with_state(state);

        for (path, method) in [
            ("/api/generate", "POST"),
            ("/v1/models", "GET"),
            ("/v1/chat/completions", "POST"),
            ("/v1/completions", "POST"),
            ("/v1/messages", "POST"),
        ] {
            let absent = Request::builder()
                .method(method)
                .uri(path)
                .body(axum::body::Body::empty())
                .unwrap();
            assert_eq!(
                app.clone().oneshot(absent).await.unwrap().status(),
                StatusCode::UNAUTHORIZED
            );

            let connection = Request::builder()
                .method(method)
                .uri(path)
                .header("authorization", "Bearer connection-secret")
                .body(axum::body::Body::empty())
                .unwrap();
            assert_eq!(
                app.clone().oneshot(connection).await.unwrap().status(),
                StatusCode::FORBIDDEN
            );

            let active = Request::builder()
                .method(method)
                .uri(path)
                .header("x-api-key", "sk-active")
                .body(axum::body::Body::empty())
                .unwrap();
            assert_eq!(
                app.clone().oneshot(active).await.unwrap().status(),
                StatusCode::OK
            );

            let independent = Request::builder()
                .method(method)
                .uri(path)
                .header("authorization", "Bearer stale-api-key")
                .header("x-api-key", "sk-active")
                .body(axum::body::Body::empty())
                .unwrap();
            assert_eq!(
                app.clone().oneshot(independent).await.unwrap().status(),
                StatusCode::OK
            );
        }
    }

    #[tokio::test]
    async fn relay_result_ticket_is_sufficient_without_a_client_api_key() {
        let state = testkit::state_with("gateway", vec![]).await;
        let ticket = state.reply_inbox.register();
        let body = crate::wire::encode(
            &json!({"ticket": ticket.id(), "token_id": 1234, "done": true}),
            None,
            crate::wire::WireDtype::F16,
        )
        .unwrap();
        let app = Router::new()
            .route(crate::direct::RELAY_RESULT_PATH, post(handle_relay_result))
            .with_state(state);

        let response = app
            .oneshot(
                Request::post(crate::direct::RELAY_RESULT_PATH)
                    .header("content-type", "application/octet-stream")
                    .body(axum::body::Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn remote_stream_result_ticket_is_sufficient_without_a_client_api_key() {
        let state = testkit::state_with("gateway", vec![]).await;
        let mut ticket = state.reply_inbox.register_stream();
        let body = crate::wire::encode(
            &json!({
                "ticket": ticket.id(),
                "accepted": [{"token_id": 1234}],
                "done": true,
            }),
            None,
            crate::wire::WireDtype::F16,
        )
        .unwrap();
        let app = Router::new()
            .route(
                crate::direct::REMOTE_STREAM_RESULT_PATH,
                post(handle_remote_stream_result),
            )
            .with_state(state);

        let response = app
            .oneshot(
                Request::post(crate::direct::REMOTE_STREAM_RESULT_PATH)
                    .header("content-type", "application/octet-stream")
                    .body(axum::body::Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            ticket.recv().await.unwrap()["accepted"][0]["token_id"],
            1234
        );
    }

    #[tokio::test]
    async fn local_admin_boundary_does_not_restrict_pipeline_routes() {
        let state = testkit::state_with("eu", vec![]).await;
        state.auth.write().await.profile = crate::profile::NodeProfile::Admin;
        let app: Router = Router::new()
            .route("/api/ui/new-admin-endpoint", get(|| async { "admin" }))
            .route("/assets/app.js", get(|| async { "javascript" }))
            .route("/v1/pipeline-fallback", get(|| async { "pipeline" }))
            .with_state(state.clone())
            .layer(middleware::from_fn_with_state(
                state,
                require_admin_for_surface,
            ));

        let mut admin_request = Request::builder()
            .uri("/api/ui/new-admin-endpoint")
            .body(axum::body::Body::empty())
            .unwrap();
        admin_request
            .extensions_mut()
            .insert(crate::serve::PeerAddr("192.0.2.7:1234".parse().unwrap()));
        let admin_response = app.clone().oneshot(admin_request).await.unwrap();
        assert_eq!(admin_response.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            admin_response
                .headers()
                .get("content-type")
                .and_then(|value| value.to_str().ok()),
            Some("text/html; charset=utf-8")
        );
        let admin_body = axum::body::to_bytes(admin_response.into_body(), usize::MAX)
            .await
            .unwrap();
        let admin_body = String::from_utf8(admin_body.to_vec()).unwrap();
        assert!(admin_body.contains("127.0.0.1"));
        assert!(admin_body.contains("This administrative interface is available only"));
        assert!(admin_body.contains("Esta interface administrativa está disponível apenas"));
        assert!(!admin_body.contains("node_id"));
        assert!(!admin_body.contains("version"));

        let mut asset_request = Request::builder()
            .uri("/assets/app.js")
            .body(axum::body::Body::empty())
            .unwrap();
        asset_request
            .extensions_mut()
            .insert(crate::serve::PeerAddr("192.0.2.7:1234".parse().unwrap()));
        let asset_response = app.clone().oneshot(asset_request).await.unwrap();
        assert_eq!(asset_response.status(), StatusCode::FORBIDDEN);
        let asset_body = axum::body::to_bytes(asset_response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(!asset_body.starts_with(b"javascript"));

        let pipeline_request = Request::builder()
            .uri("/v1/pipeline-fallback")
            .header("authorization", "Bearer eu")
            .body(axum::body::Body::empty())
            .unwrap();
        let pipeline_response = app.oneshot(pipeline_request).await.unwrap();
        assert_eq!(pipeline_response.status(), StatusCode::OK);
    }

    /// The interface polls `/api/ui/network-chat` and its neighbours with the
    /// connection key as a bearer and no internal marker. Probing each of those
    /// calls as a node-to-node one logged "the connection key does not match"
    /// about two hundred times a minute on a machine nobody had misconfigured.
    #[tokio::test]
    async fn a_browser_call_with_the_connection_key_is_not_logged_as_a_refused_node_call() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tracing_subscriber::prelude::*;

        struct WarnCounter(Arc<AtomicUsize>);
        impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for WarnCounter {
            fn on_event(
                &self,
                event: &tracing::Event<'_>,
                _ctx: tracing_subscriber::layer::Context<'_, S>,
            ) {
                if *event.metadata().level() <= tracing::Level::WARN {
                    self.0.fetch_add(1, Ordering::Relaxed);
                }
            }
        }

        let warnings = Arc::new(AtomicUsize::new(0));
        let _guard = tracing::subscriber::set_default(
            tracing_subscriber::registry().with(WarnCounter(warnings.clone())),
        );
        let state = testkit::state_with("eu", vec![]).await;
        {
            let mut cfg = state.auth.write().await;
            cfg.profile = crate::profile::NodeProfile::Worker;
            cfg.connection_key = "cluster-secret".into();
        }
        let app: Router = Router::new()
            .route(
                "/api/ui/network-chat",
                get(|_: crate::auth::ConnectionAuth| async { "snapshot" }),
            )
            .with_state(state.clone())
            .layer(middleware::from_fn_with_state(
                state,
                require_admin_for_surface,
            ));

        let mut request = Request::builder()
            .uri("/api/ui/network-chat")
            .header("authorization", "Bearer cluster-secret")
            .body(axum::body::Body::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(crate::serve::PeerAddr("[::1]:60332".parse().unwrap()));
        let response = app.oneshot(request).await.unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(warnings.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn exposed_admin_boundary_requires_and_accepts_the_human_token() {
        let state = testkit::state_with("cluster-secret", vec![]).await;
        state.auth.write().await.profile = crate::profile::NodeProfile::Admin;
        {
            let mut cfg = state.auth.write().await;
            cfg.admin_exposure = crate::config::AdminExposure::Network;
            cfg.admin_access_token =
                Some(crate::auth::hash_admin_password("person-secret").unwrap());
        }
        let app: Router = Router::new()
            .route("/api/ui/new-admin-endpoint", get(|| async { "admin" }))
            .with_state(state.clone())
            .layer(middleware::from_fn_with_state(
                state,
                require_admin_for_surface,
            ));

        let mut without_token = Request::builder()
            .uri("/api/ui/new-admin-endpoint")
            .body(axum::body::Body::empty())
            .unwrap();
        without_token
            .extensions_mut()
            .insert(crate::serve::PeerAddr("192.0.2.7:1234".parse().unwrap()));
        let rejected = app.clone().oneshot(without_token).await.unwrap();
        assert_eq!(rejected.status(), StatusCode::UNAUTHORIZED);

        let mut with_token = Request::builder()
            .uri("/api/ui/new-admin-endpoint")
            .header(crate::auth::ADMIN_ACCESS_TOKEN_HEADER, "person-secret")
            .body(axum::body::Body::empty())
            .unwrap();
        with_token
            .extensions_mut()
            .insert(crate::serve::PeerAddr("192.0.2.7:1234".parse().unwrap()));
        let accepted = app.oneshot(with_token).await.unwrap();
        assert_eq!(accepted.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn non_admin_profiles_cannot_reach_admin_routes_without_internal_authority() {
        for profile in [
            crate::profile::NodeProfile::Visitor,
            crate::profile::NodeProfile::Worker,
        ] {
            let state = testkit::state_with("connection-secret", vec![]).await;
            {
                let mut auth = state.auth.write().await;
                auth.connection_key = "connection-secret".into();
                auth.profile = profile;
            }
            let app = Router::new()
                .merge(crate::admin::admin_routes())
                .merge(crate::webui::routes())
                .with_state(state.clone())
                .layer(middleware::from_fn_with_state(
                    state,
                    require_admin_for_surface,
                ));
            // Blocking or promoting a machine stays administrative even after
            // the read of the same prefix (`GET /admin/nodes`) opens up
            // to `node`.
            for path in [
                "/admin/nodes/outra/block",
                "/admin/nodes/outra/promote-admin",
            ] {
                let mut request = Request::builder()
                    .method("POST")
                    .uri(path)
                    .header("authorization", "Bearer connection-secret")
                    .header("x-pom-profile", "admin")
                    .body(axum::body::Body::empty())
                    .unwrap();
                request
                    .extensions_mut()
                    .insert(crate::serve::PeerAddr("127.0.0.1:1234".parse().unwrap()));

                let response = app.clone().oneshot(request).await.unwrap();
                assert_eq!(
                    response.status(),
                    StatusCode::FORBIDDEN,
                    "perfil={profile}, path={path}"
                );
                let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .unwrap();
                let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(body["error"], "profile not authorized for this route");
            }
        }
    }

    /// The connection key says "a member", not which one: every member holds
    /// it, inference nodes included. An administrative route asked by another
    /// node takes a request signed by an admin of the trust chain.
    #[tokio::test]
    async fn node_to_node_admin_routes_need_an_admin_signature_not_just_the_key() {
        let state = testkit::state_with("connection-secret", vec![]).await;
        {
            let mut auth = state.auth.write().await;
            auth.connection_key = "connection-secret".into();
            auth.profile = crate::profile::NodeProfile::Worker;
            auth.admin_exposure = crate::config::AdminExposure::Network;
        }
        let app = Router::new()
            .route("/api/ui/stop-inference", get(|| async { StatusCode::OK }))
            .with_state(state.clone())
            .layer(middleware::from_fn_with_state(
                state.clone(),
                require_admin_for_surface,
            ));
        let path = "/api/ui/stop-inference";
        let from_peer = |mut request: Request<axum::body::Body>| {
            request
                .extensions_mut()
                .insert(crate::serve::PeerAddr("192.0.2.7:1234".parse().unwrap()));
            request
        };

        let browser = from_peer(
            Request::get(path)
                .header("authorization", "Bearer connection-secret")
                .body(axum::body::Body::empty())
                .unwrap(),
        );
        assert_eq!(
            app.clone().oneshot(browser).await.unwrap().status(),
            StatusCode::FORBIDDEN,
            "a browser request does not inherit node authority"
        );

        // The key and the node-to-node marker, with no signature: any member
        // could send this.
        let key_only = from_peer(
            Request::get(path)
                .header("authorization", "Bearer connection-secret")
                .header(crate::auth::INTERNAL_NODE_REQUEST_HEADER, "1")
                .body(axum::body::Body::empty())
                .unwrap(),
        );
        let refused = app.clone().oneshot(key_only).await.unwrap();
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            testkit::body_of(refused).await["reason"],
            "signature_required"
        );

        // Signed by the principal of the trust chain.
        let mut signed = Request::get(path);
        for (name, value) in state
            .signed_control_headers("GET", path, b"")
            .unwrap()
            .iter()
        {
            signed = signed.header(name, value);
        }
        let signed = from_peer(signed.body(axum::body::Body::empty()).unwrap());
        assert_eq!(app.oneshot(signed).await.unwrap().status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn what_a_node_may_ask_of_another_depends_on_who_it_is() {
        use crate::webui::RouteScope::{
            AnyAdmin, AnyMember, HandlerAuth, LocalOnly, PrincipalOnly, ServingMember,
        };
        let mut worker = testkit::peer("worker", "worker", 8090);
        worker.profile = crate::profile::NodeProfile::Worker;
        let mut infer = testkit::peer("infer", "infer", 8091);
        infer.profile = crate::profile::NodeProfile::Visitor;
        let state = testkit::state_with("principal", vec![worker, infer]).await;
        let principal_of = |node_id: &str| crate::network_authority::AuthorityPrincipal {
            node_id: node_id.into(),
            peer_id: String::new(),
            pubkey: format!("pubkey-of-{node_id}"),
        };
        let admin = state.authority_principal.clone();

        // Inference from another node is for consumers (need-to-know workers
        // spec, 12.4): the admin and a visitor, never a worker while the
        // network keeps the models to visitors.
        assert!(caller_may_consume(&state, &admin).await);
        assert!(caller_may_consume(&state, &principal_of("infer")).await);
        assert!(!caller_may_consume(&state, &principal_of("worker")).await);
        assert!(!caller_may_consume(&state, &principal_of("stranger")).await);
        assert!(crate::webui::is_inference_route("/v1/chat/completions"));
        assert!(!crate::webui::is_inference_route("/v1/gateway/delegate"));

        // Routes that govern the network: the principal's signature, nothing less.
        assert_eq!(
            caller_may_ask(&state, PrincipalOnly, None).await,
            Err("signature_required")
        );
        assert_eq!(
            caller_may_ask(&state, PrincipalOnly, Some(&admin)).await,
            Ok(())
        );
        assert_eq!(
            caller_may_ask(&state, PrincipalOnly, Some(&principal_of("worker"))).await,
            Err("principal_required")
        );
        assert_eq!(
            caller_may_ask(&state, PrincipalOnly, Some(&principal_of("infer"))).await,
            Err("principal_required")
        );
        // Deploy routes: an admin's signature, and a plain member is not one.
        assert_eq!(
            caller_may_ask(&state, AnyAdmin, None).await,
            Err("signature_required")
        );
        assert_eq!(caller_may_ask(&state, AnyAdmin, Some(&admin)).await, Ok(()));
        assert_eq!(
            caller_may_ask(&state, AnyAdmin, Some(&principal_of("worker"))).await,
            Err("admin_required")
        );

        // Routes of a serving node: a peer that is not an inference node.
        assert_eq!(
            caller_may_ask(&state, ServingMember, None).await,
            Err("signature_required")
        );
        assert_eq!(
            caller_may_ask(&state, ServingMember, Some(&admin)).await,
            Ok(())
        );
        // Its announce alone does not make it one: an admin has to have
        // admitted it as a worker.
        assert_eq!(
            caller_may_ask(&state, ServingMember, Some(&principal_of("worker"))).await,
            Err("role_unattested")
        );
        testkit::admit(&state, "worker", crate::config::EnrollmentRole::Worker);
        assert_eq!(
            caller_may_ask(&state, ServingMember, Some(&principal_of("worker"))).await,
            Ok(())
        );
        assert_eq!(
            caller_may_ask(&state, ServingMember, Some(&principal_of("infer"))).await,
            Err("visitor_caller")
        );
        assert_eq!(
            caller_may_ask(&state, ServingMember, Some(&principal_of("stranger"))).await,
            Err("unknown_caller")
        );

        // A machine admitted as a visitor stays one for the admins whatever
        // it announces or carries: the role is granted at admission.
        assert!(state.network_chat.decide_admission("worker", None));
        state
            .network_chat
            .request_admission(
                "worker",
                Default::default(),
                crate::config::EnrollmentRole::Visitor,
            )
            .unwrap();
        assert_eq!(
            caller_may_ask(&state, ServingMember, Some(&principal_of("worker"))).await,
            Err("visitor_caller")
        );

        // Inference and the common routes are open to every member.
        for scope in [AnyMember, HandlerAuth] {
            assert_eq!(caller_may_ask(&state, scope, None).await, Ok(()));
            assert_eq!(
                caller_may_ask(&state, scope, Some(&principal_of("infer"))).await,
                Ok(())
            );
        }
        // A machine's own operator routes are reached by no other node, not
        // even by the principal's signature.
        for issuer in [None, Some(&admin), Some(&principal_of("infer"))] {
            assert_eq!(
                caller_may_ask(&state, LocalOnly, issuer).await,
                Err("local_operator_only")
            );
        }
    }

    /// The admission list decides the role at the serving gate when it names
    /// the member. A machine approved as a worker does not become a visitor
    /// by announcing itself one - the announce claims a role it was not given
    /// - and a ban ends the approval; the newer decision decides.
    #[tokio::test]
    async fn the_roster_decides_the_role_at_the_serving_gate() {
        use crate::webui::RouteScope::ServingMember;
        let mut worker = testkit::peer("worker", "worker", 8090);
        worker.profile = crate::profile::NodeProfile::Worker;
        let state = testkit::state_with("principal", vec![worker]).await;
        let principal_of = |node_id: &str| crate::network_authority::AuthorityPrincipal {
            node_id: node_id.into(),
            peer_id: String::new(),
            pubkey: format!("pubkey-of-{node_id}"),
        };

        // A worker approved on the roster is one whatever it announces.
        state
            .network_chat
            .request_admission(
                "worker",
                Default::default(),
                crate::config::EnrollmentRole::Worker,
            )
            .unwrap();
        assert!(state.network_chat.decide_admission(
            "worker",
            Some(crate::network_lobby::AdmissionStatus::Approved)
        ));
        {
            let mut peers = state.network.peers.write().await;
            peers
                .get_mut("worker")
                .expect("the peer is in the table")
                .profile = crate::profile::NodeProfile::Visitor;
        }
        assert_eq!(
            caller_may_ask(&state, ServingMember, Some(&principal_of("worker"))).await,
            Ok(()),
            "the roster names it a worker; the visitor announce is not its role"
        );

        // The ban ends the approval: the list no longer names a worker.
        assert!(state.network_chat.decide_admission(
            "worker",
            Some(crate::network_lobby::AdmissionStatus::Banned)
        ));
        assert_eq!(
            caller_may_ask(&state, ServingMember, Some(&principal_of("worker"))).await,
            Err("role_unattested")
        );

        // Re-admitted as a visitor after the ban - the removal erased the old
        // record first, as the member-removal flow does - the roster decides it
        // is a visitor for the serving routes: the machine's announce no
        // longer changes the answer.
        assert!(state.network_chat.decide_admission("worker", None));
        state
            .network_chat
            .request_admission(
                "worker",
                Default::default(),
                crate::config::EnrollmentRole::Visitor,
            )
            .unwrap();
        assert!(state.network_chat.decide_admission(
            "worker",
            Some(crate::network_lobby::AdmissionStatus::Approved)
        ));
        assert_eq!(
            caller_may_ask(&state, ServingMember, Some(&principal_of("worker"))).await,
            Err("visitor_caller")
        );
    }

    /// On a node that holds no admission list - a plain worker judging its
    /// own callers - what an admin answered decides (network key identity
    /// spec, 4.5). A worker announcing a visitor's profile passes; a visitor
    /// announcing a worker's is refused; an announce no admin answered about
    /// still decides a visitor.
    #[tokio::test]
    async fn an_admins_answer_decides_the_role_where_no_list_lives() {
        use crate::webui::RouteScope::ServingMember;
        let mut worker = testkit::peer("vworker", "vworker", 8092);
        worker.profile = crate::profile::NodeProfile::Visitor;
        let mut visitor = testkit::peer("vvisitor", "vvisitor", 8093);
        visitor.profile = crate::profile::NodeProfile::Worker;
        let mut legacy = testkit::peer("legacy", "legacy", 8094);
        legacy.profile = crate::profile::NodeProfile::Visitor;
        let member = testkit::state_with("member", vec![worker.clone(), visitor.clone(), legacy]).await;
        member.network_chat.detach_shared();
        crate::webui::install_member_oracles(&member);
        testkit::answered(&member, &worker, crate::config::EnrollmentRole::Worker, false);
        testkit::answered(&member, &visitor, crate::config::EnrollmentRole::Visitor, true);
        let principal_of = |node_id: &str| crate::network_authority::AuthorityPrincipal {
            node_id: node_id.into(),
            peer_id: String::new(),
            pubkey: format!("pubkey-of-{node_id}"),
        };
        assert_eq!(
            caller_may_ask(&member, ServingMember, Some(&principal_of("vworker"))).await,
            Ok(()),
            "an admin answered it is a worker; the visitor announce is not its role"
        );
        assert_eq!(
            caller_may_ask(&member, ServingMember, Some(&principal_of("vvisitor"))).await,
            Err("visitor_caller"),
            "an admin answered it is a visitor; the worker announce does not lift it"
        );
        assert_eq!(
            caller_may_ask(&member, ServingMember, Some(&principal_of("legacy"))).await,
            Err("visitor_caller"),
            "with no list and no answer the announce still decides"
        );
    }

    fn router_with_surface_gate(state: &GatewayState, paths: &[&'static str]) -> Router {
        let mut app = Router::new();
        for path in paths {
            app = app.route(path, axum::routing::any(|| async { StatusCode::OK }));
        }
        app.with_state(state.clone())
            .layer(middleware::from_fn_with_state(
                state.clone(),
                require_admin_for_surface,
            ))
    }

    fn from_another_node(
        method: axum::http::Method,
        path: &str,
        headers: Option<reqwest::header::HeaderMap>,
    ) -> Request<axum::body::Body> {
        let mut request = Request::builder().method(method).uri(path);
        match headers {
            Some(headers) => {
                for (name, value) in headers.iter() {
                    request = request.header(name, value);
                }
            }
            None => {
                request = request
                    .header("authorization", "Bearer connection-secret")
                    .header(crate::auth::INTERNAL_NODE_REQUEST_HEADER, "1");
            }
        }
        let mut request = request.body(axum::body::Body::empty()).unwrap();
        request
            .extensions_mut()
            .insert(crate::serve::PeerAddr("192.0.2.9:1234".parse().unwrap()));
        request
    }

    /// The connection key with the node-to-node marker is what every member
    /// holds. Sent to the principal, an unsigned leave used to detach the
    /// principal itself or have it forward the removal of any machine.
    #[tokio::test]
    async fn an_unsigned_leave_from_another_node_is_refused() {
        let state = testkit::state_with("principal", vec![]).await;
        {
            let mut auth = state.auth.write().await;
            auth.connection_key = "connection-secret".into();
            auth.admin_exposure = crate::config::AdminExposure::Network;
        }
        let app = router_with_surface_gate(&state, &["/api/ui/leave"]);
        let refused = app
            .clone()
            .oneshot(from_another_node(
                axum::http::Method::POST,
                "/api/ui/leave",
                None,
            ))
            .await
            .unwrap();
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            testkit::body_of(refused).await["reason"],
            "principal_required"
        );

        let signed = state
            .signed_control_headers("POST", "/api/ui/leave", b"")
            .unwrap();
        let allowed = app
            .oneshot(from_another_node(
                axum::http::Method::POST,
                "/api/ui/leave",
                Some(signed),
            ))
            .await
            .unwrap();
        assert_eq!(allowed.status(), StatusCode::OK);
    }

    /// A secondary admin removes a worker or a visitor; an admin is removed
    /// by the principal alone.
    #[tokio::test]
    async fn a_secondary_admin_removes_members_but_not_admins() {
        let secondary_node = testkit::state_with_secondary_admin("secondary", vec![]).await;
        let chain = secondary_node.admin_trust.document();
        let secondary = secondary_node.authority_principal.clone();
        let mut seen = testkit::peer("secondary", "secondary", 8092);
        seen.pubkey = secondary.pubkey.clone();
        seen.endpoint_id = Some(secondary.pubkey.clone());
        let ask = |target: GatewayState| {
            let signed = secondary_node
                .signed_control_headers("POST", "/api/ui/leave", b"")
                .unwrap();
            async move {
                let app = router_with_surface_gate(&target, &["/api/ui/leave"]);
                let response = app
                    .oneshot(from_another_node(
                        axum::http::Method::POST,
                        "/api/ui/leave",
                        Some(signed),
                    ))
                    .await
                    .unwrap();
                let status = response.status();
                if status.is_success() {
                    return (status, serde_json::Value::Null);
                }
                (status, testkit::body_of(response).await["reason"].clone())
            }
        };

        let mut worker = testkit::state_with("worker", vec![seen.clone()]).await;
        worker.admin_trust =
            Arc::new(crate::network_authority::NetworkAuthority::in_memory(chain.clone()).unwrap());
        assert_eq!(ask(worker).await.0, StatusCode::OK);

        // The target is the principal: an admin, removed by nobody else.
        let mut admin = testkit::state_with("primary", vec![seen]).await;
        admin.authority_principal = chain.principal();
        admin.admin_trust = Arc::new(crate::network_authority::NetworkAuthority::in_memory(chain).unwrap());
        let (status, reason) = ask(admin).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(reason, "principal_required");
    }

    /// Admin delegation is the worker's own consent, enforced by the worker:
    /// without it an admin's signed request to download a model or to touch
    /// its plugins is refused as the operator's; with it the same request
    /// passes. Delegation opens nothing else of the operator's.
    #[tokio::test]
    async fn a_worker_takes_plugin_and_download_requests_from_an_admin_only_when_delegated() {
        let secondary_node = testkit::state_with_secondary_admin("secondary", vec![]).await;
        let chain = secondary_node.admin_trust.document();
        let secondary = secondary_node.authority_principal.clone();
        let mut seen = testkit::peer("secondary", "secondary", 8092);
        seen.pubkey = secondary.pubkey.clone();
        seen.endpoint_id = Some(secondary.pubkey.clone());
        let mut worker = testkit::state_with("worker", vec![seen]).await;
        worker.admin_trust = Arc::new(crate::network_authority::NetworkAuthority::in_memory(chain).unwrap());
        worker.auth.write().await.profile = crate::profile::NodeProfile::Worker;
        let paths = [
            "/api/ui/plugins/activate",
            "/api/ui/plugins/github-repositories/repo/install",
            "/api/ui/model-provider/downloads",
            "/api/ui/network/node-name",
        ];
        let app = router_with_surface_gate(&worker, &paths);
        let ask = |path: &'static str| {
            let app = app.clone();
            let signed = secondary_node
                .signed_control_headers("POST", path, b"")
                .unwrap();
            async move {
                let response = app
                    .oneshot(from_another_node(
                        axum::http::Method::POST,
                        path,
                        Some(signed),
                    ))
                    .await
                    .unwrap();
                let status = response.status();
                if status.is_success() {
                    return (status, serde_json::Value::Null);
                }
                (status, testkit::body_of(response).await["reason"].clone())
            }
        };

        for path in &paths {
            let (status, reason) = ask(path).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
            assert_eq!(reason, "local_operator_only", "{path}");
        }

        worker.auth.write().await.admin_delegated = true;
        for path in &paths[..3] {
            assert_eq!(ask(path).await.0, StatusCode::OK, "{path}");
        }
        let (status, reason) = ask("/api/ui/network/node-name").await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(reason, "local_operator_only");
    }

    /// API keys, plugins, the machine's name, relay and networks belong to
    /// the operator at that machine. Neither the connection key nor a signed
    /// request from another node reaches them.
    #[tokio::test]
    async fn another_node_never_reaches_the_operator_routes() {
        let state = testkit::state_with("principal", vec![]).await;
        {
            let mut auth = state.auth.write().await;
            auth.connection_key = "connection-secret".into();
            auth.admin_exposure = crate::config::AdminExposure::Network;
        }
        let paths = [
            "/admin/api-keys",
            "/api/ui/plugins/activate",
            "/api/ui/network/node-name",
            "/api/ui/network/relay",
            "/api/ui/network/leave",
            "/api/ui/memberships",
            "/api/ui/memberships/abcd1234",
            "/api/ui/memberships/abcd1234/unload",
            "/api/ui/networks/custom",
            "/api/ui/network-chat/lobby/admission",
            "/api/ui/rejoin",
            "/api/ui/requests",
        ];
        let app = router_with_surface_gate(&state, &paths);
        for path in paths {
            let unsigned = app
                .clone()
                .oneshot(from_another_node(axum::http::Method::POST, path, None))
                .await
                .unwrap();
            assert_eq!(unsigned.status(), StatusCode::FORBIDDEN, "{path}");
            assert_eq!(
                testkit::body_of(unsigned).await["reason"],
                "local_operator_only",
                "{path}"
            );
            let headers = state.signed_control_headers("POST", path, b"").unwrap();
            let signed = app
                .clone()
                .oneshot(from_another_node(
                    axum::http::Method::POST,
                    path,
                    Some(headers),
                ))
                .await
                .unwrap();
            assert_eq!(signed.status(), StatusCode::FORBIDDEN, "{path}");
        }
    }

    fn demo_membership(
        id: &str,
        role: crate::memberships::RemoteRole,
    ) -> crate::memberships::RemoteMembership {
        crate::memberships::RemoteMembership {
            network_id: crate::memberships::NetworkId::new(id),
            display_name: "POM-NETWORK".into(),
            role,
            connection_key: "member-key".into(),
            network: crate::config::NetworkSettings {
                public_name: "POM-NETWORK".into(),
                ..Default::default()
            },
            bootstrap_nodes: vec![],
            relay_peers: vec![],
            delegated: false,
            quotas: Default::default(),
            joined_at: 0,
            inference_port: None,
            validator: false,
            verify_answers: false,
            asks_per_day: None,
        }
    }

    /// On a demonstration node that works for another network, a person's
    /// browser call reads that network (its worker membership), never the
    /// node's own; the operator and node-to-node calls keep their routing.
    #[tokio::test]
    async fn a_demo_visitor_reads_the_worker_membership() {
        let state = testkit::state_with("demo-node", vec![]).await;
        let user = crate::user_session::UserIdentity {
            user_id: "u1".into(),
            label: "Ana".into(),
            email: None,
            provider: "google".into(),
            plugin: "logs".into(),
        };
        let user_session = state.admin_sessions.lock().await.issue_user(user);
        let operator_session = state.admin_sessions.lock().await.issue("operator-token");
        let cookie = crate::auth::admin_session_cookie_name(&axum::http::HeaderMap::new(), false);
        let request = |session: &str| {
            Request::builder()
                .uri("/api/ui/cluster")
                .header("cookie", format!("{cookie}={session}"))
                .body(axum::body::Body::empty())
                .unwrap()
        };
        let ask = |requested: bool, request: Request<axum::body::Body>| {
            let state = state.clone();
            async move { demo_visitor_network_when(requested, &state, &request).await }
        };
        // No worker membership: the own network.
        assert_eq!(ask(true, request(&user_session)).await, None);
        state
            .auth
            .write()
            .await
            .memberships
            .remote
            .push(demo_membership(
                "visited",
                crate::memberships::RemoteRole::Visitor,
            ));
        assert_eq!(ask(true, request(&user_session)).await, None);
        state
            .auth
            .write()
            .await
            .memberships
            .remote
            .push(demo_membership(
                "worked",
                crate::memberships::RemoteRole::Worker,
            ));
        let worked = Some(crate::memberships::NetworkId::new("worked"));
        assert_eq!(ask(true, request(&user_session)).await, worked);
        // Not a demonstration, the operator, a peer, no session: unchanged.
        assert_eq!(ask(false, request(&user_session)).await, None);
        assert_eq!(ask(true, request(&operator_session)).await, None);
        let mut from_peer = request(&user_session);
        from_peer
            .extensions_mut()
            .insert(crate::serve::TransportPeer {
                node_id: "peer".into(),
                pubkey: "peer-pk".into(),
            });
        assert_eq!(ask(true, from_peer).await, None);
        assert_eq!(ask(true, request("unknown")).await, None);
    }

    /// End to end through the real router: on a demonstration node with a
    /// worker membership a person's session reads that network, a write
    /// stays refused, a call naming another network keeps it, and the
    /// operator stays on the own network.
    /// The Dashboard of a joined network reads its deployments on the
    /// operator's session, with no connection key: only those reads, only
    /// with a session, and never for a call another node made.
    #[tokio::test]
    async fn the_operator_reads_a_joined_networks_deployments_without_its_key() {
        let own = testkit::state_with("joined-reads", vec![]).await;
        let hash = crate::auth::hash_admin_password("operator-secret").unwrap();
        {
            let mut cfg = own.auth.write().await;
            cfg.admin_exposure = crate::config::AdminExposure::Network;
            cfg.admin_access_token = Some(hash.clone());
            cfg.connection_key = "own-connection-key".into();
        }
        let joined = demo_membership("joined-reads-net", crate::memberships::RemoteRole::Worker);
        let config = crate::registry::membership_config(&own.auth.read().await.clone(), &joined);
        let mut member = own.clone();
        member.auth = std::sync::Arc::new(tokio::sync::RwLock::new(config));
        member.auth.write().await.connection_key = "joined-connection-key".into();
        super::http::TEST_MEMBER_STATES
            .with(|states| states.borrow_mut().insert(joined.network_id.clone(), member));
        let app =
            super::http::with_membership_dispatch(own.clone(), super::http::build_app(own.clone()));
        let session = own.admin_sessions.lock().await.issue(&hash);
        let cookie = crate::auth::admin_session_cookie_name(&axum::http::HeaderMap::new(), false);
        let call = |method: &str, path: &str, signed_in: bool, scoped: bool, node: bool| {
            let mut request = Request::builder().method(method).uri(path);
            if signed_in {
                request = request.header("cookie", format!("{cookie}={session}"));
            }
            if node {
                request = request.header(crate::auth::INTERNAL_NODE_REQUEST_HEADER, "1");
            }
            let mut request = request.body(axum::body::Body::empty()).unwrap();
            request.extensions_mut().insert(crate::serve::PeerAddr(
                "203.0.113.7:5000".parse().unwrap(),
            ));
            if scoped {
                request
                    .extensions_mut()
                    .insert(crate::registry::CallNetwork(joined.network_id.clone()));
            }
            let app = app.clone();
            async move { app.oneshot(request).await.unwrap().status() }
        };
        for path in ["/api/ui/deployments", "/api/ui/image-deployments"] {
            assert_eq!(call("GET", path, true, true, false).await, StatusCode::OK);
            // No session, the own network without its key, and a node's call.
            assert_ne!(call("GET", path, false, true, false).await, StatusCode::OK);
            assert_eq!(
                call("GET", path, true, false, false).await,
                StatusCode::UNAUTHORIZED
            );
            assert_ne!(call("GET", path, true, true, true).await, StatusCode::OK);
        }
        // A write, and a read outside the list, still ask for the key.
        assert!(!call("POST", "/api/ui/image-undeploy", true, true, false)
            .await
            .is_success());
        assert!(!call("GET", "/api/ui/network-chat", true, true, false)
            .await
            .is_success());
    }

    #[tokio::test]
    async fn a_demo_visitor_is_served_by_the_worker_membership_router() {
        crate::user_session::TEST_DEMO.with(|demo| demo.set(true));
        let own = testkit::state_with("demo-e2e", vec![]).await;
        let mut own_settings = own.auth.read().await.network.clone();
        own_settings.public_name = "Own network".into();
        own.auth.write().await.network = own_settings.clone();
        own.database.save_network_settings(&own_settings).unwrap();
        {
            let mut cfg = own.auth.write().await;
            cfg.admin_exposure = crate::config::AdminExposure::Network;
            cfg.admin_access_token =
                Some(crate::auth::hash_admin_password("person-secret").unwrap());
            cfg.connection_key = "own-connection-key".into();
            // A demonstration node is the principal of its own network.
            cfg.profile = crate::profile::NodeProfile::Admin;
        }
        let member_state = |id: &str, name: &str| {
            let mut member = demo_membership(id, crate::memberships::RemoteRole::Worker);
            member.network.public_name = name.into();
            member
        };
        let worked = member_state("e2e-worked", "POM-NETWORK");
        let other = member_state("e2e-other", "OTHER");
        own.auth
            .write()
            .await
            .memberships
            .remote
            .push(worked.clone());
        for member in [&worked, &other] {
            let config = crate::registry::membership_config(&own.auth.read().await.clone(), member);
            let mut state = own.clone();
            state.auth = std::sync::Arc::new(tokio::sync::RwLock::new(config));
            super::http::TEST_MEMBER_STATES
                .with(|states| states.borrow_mut().insert(member.network_id.clone(), state));
        }
        let app =
            super::http::with_membership_dispatch(own.clone(), super::http::build_app(own.clone()));
        let user = crate::user_session::UserIdentity {
            user_id: "e2e".into(),
            label: "Ana".into(),
            email: None,
            provider: "google".into(),
            plugin: "logs".into(),
        };
        let session = own.admin_sessions.lock().await.issue_user(user);
        let cookie = crate::auth::admin_session_cookie_name(&axum::http::HeaderMap::new(), false);
        let call = |method: &str, path: &str, as_user: bool, named: Option<&str>| {
            let mut request = Request::builder().method(method).uri(path);
            request = if as_user {
                request.header("cookie", format!("{cookie}={session}"))
            } else {
                request
                    .header(crate::auth::ADMIN_ACCESS_TOKEN_HEADER, "person-secret")
                    .header("authorization", "Bearer own-connection-key")
            };
            if method == "POST" {
                request = request.header("content-type", "application/json");
            }
            let body = if method == "POST" { "{}" } else { "" };
            let mut request = request.body(axum::body::Body::from(body)).unwrap();
            let addr = if as_user {
                "203.0.113.7:5000"
            } else {
                "127.0.0.1:5000"
            };
            request
                .extensions_mut()
                .insert(crate::serve::PeerAddr(addr.parse().unwrap()));
            if let Some(named) = named {
                request
                    .extensions_mut()
                    .insert(crate::registry::CallNetwork(
                        crate::memberships::NetworkId::new(named),
                    ));
            }
            app.clone().oneshot(request)
        };
        let name = |response: Response| async move {
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes)
                .unwrap_or_else(|_| json!({"raw": String::from_utf8_lossy(&bytes)}));
            let name = body["network"]["public_name"].as_str().map(str::to_string);
            (status, name.unwrap_or_else(|| body.to_string()))
        };
        let read = name(
            call("GET", "/api/ui/network/info", true, None)
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(read, (StatusCode::OK, "POM-NETWORK".to_string()));
        let cluster = call("GET", "/api/ui/cluster", true, None).await.unwrap();
        assert_eq!(cluster.status(), StatusCode::OK);
        // The demonstration keeps its own surface: the screens follow this
        // node's profile, not the worker role it holds in the served network.
        let own_profile = own.auth.read().await.profile.to_string();
        assert_ne!(own_profile, "worker");
        let json_of = |response: Response| async move {
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()
        };
        let node = call("GET", "/api/ui/node", true, None).await.unwrap();
        assert_eq!(node.status(), StatusCode::OK);
        let node = json_of(node).await;
        assert_eq!(node["profile"], own_profile.as_str());
        assert_eq!(node["network_name"], "POM-NETWORK");
        let cluster = json_of(call("GET", "/api/ui/cluster", true, None).await.unwrap()).await;
        assert_eq!(cluster["node"]["profile"], own_profile.as_str());
        let deployments = call("GET", "/api/ui/deployments", true, None)
            .await
            .unwrap();
        assert_eq!(deployments.status(), StatusCode::OK);
        // A route with a path parameter, matched once by the member router
        // (it used to fail with "Expected 1 but got 2").
        let page = call("GET", "/admin-ui/pieces", true, None).await.unwrap();
        let bytes = axum::body::to_bytes(page.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(
            !String::from_utf8_lossy(&bytes).contains("Wrong number of path arguments"),
            "{}",
            String::from_utf8_lossy(&bytes)
        );
        let write = call("POST", "/api/ui/network/settings", true, None)
            .await
            .unwrap();
        assert!(
            matches!(
                write.status(),
                StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
            ),
            "{}",
            write.status()
        );
        // Pieces' wallpaper: read, with the Unsplash key redacted; every
        // write (saving it, uploading or deleting an image) stays refused.
        let appearance = call("GET", "/api/ui/appearance", true, None).await.unwrap();
        assert_eq!(appearance.status(), StatusCode::OK);
        let appearance = json_of(appearance).await;
        assert!(appearance.get("wallpaper").is_some(), "{appearance}");
        assert!(appearance.get("unsplash_key").is_none(), "{appearance}");
        for (method, path) in [
            ("POST", "/api/ui/appearance"),
            ("POST", "/api/ui/appearance/images"),
            ("DELETE", "/api/ui/appearance/images/abc"),
        ] {
            let refused = call(method, path, true, None).await.unwrap();
            assert!(
                matches!(
                    refused.status(),
                    StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
                ),
                "{method} {path}: {}",
                refused.status()
            );
        }
        let named = name(
            call("GET", "/api/ui/network/info", true, Some("e2e-other"))
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(named, (StatusCode::OK, "OTHER".to_string()));
        let operator = name(
            call("GET", "/api/ui/network/info", false, None)
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(operator, (StatusCode::OK, "Own network".to_string()));
        crate::user_session::TEST_DEMO.with(|demo| demo.set(false));
    }

    /// This machine's operator, promoted to secondary admin of a network it
    /// joined, calls that network's routes from its own panel: the dispatch
    /// takes the own connection key and the operator's session in place of
    /// that network's key, which the browser never holds. Neither alone is
    /// enough (the session alone reads only the Dashboard's deployment list),
    /// and a call no header names stays on the own network.
    #[tokio::test]
    async fn the_operator_reaches_a_membership_it_administers_from_its_panel() {
        let own = testkit::state_with("scoped-operator", vec![]).await;
        let password = crate::auth::hash_admin_password("operator-secret").unwrap();
        {
            let mut cfg = own.auth.write().await;
            cfg.admin_exposure = crate::config::AdminExposure::Network;
            cfg.admin_access_token = Some(password.clone());
            cfg.connection_key = "own-connection-key".into();
            cfg.profile = crate::profile::NodeProfile::Admin;
        }
        let joined = demo_membership("scoped-admin", crate::memberships::RemoteRole::Worker);
        own.auth.write().await.memberships.remote.push(joined.clone());
        let mut config = crate::registry::membership_config(&own.auth.read().await.clone(), &joined);
        // The roster of that network names this machine.
        config.profile = crate::profile::NodeProfile::Admin;
        let mut member = own.clone();
        member.auth = std::sync::Arc::new(tokio::sync::RwLock::new(config));
        super::http::TEST_MEMBER_STATES
            .with(|states| states.borrow_mut().insert(joined.network_id.clone(), member));
        let app =
            super::http::with_membership_dispatch(own.clone(), super::http::build_app(own.clone()));
        let session = own.admin_sessions.lock().await.issue(&password);
        let cookie = crate::auth::admin_session_cookie_name(&axum::http::HeaderMap::new(), false);
        let call = |key: Option<&str>, with_session: bool, named: bool| {
            let mut request = Request::builder().method("GET").uri("/api/ui/deployments");
            if with_session {
                request = request.header("cookie", format!("{cookie}={session}"));
            }
            if let Some(key) = key {
                request = request.header("authorization", format!("Bearer {key}"));
            }
            let mut request = request.body(axum::body::Body::empty()).unwrap();
            request
                .extensions_mut()
                .insert(crate::serve::PeerAddr("203.0.113.9:5000".parse().unwrap()));
            if named {
                request.extensions_mut().insert(crate::registry::CallNetwork(
                    crate::memberships::NetworkId::new("scoped-admin"),
                ));
            }
            app.clone().oneshot(request)
        };
        let status = |response: Response| response.status();
        assert_eq!(status(call(Some("own-connection-key"), true, true).await.unwrap()), StatusCode::OK);
        // The own key without the operator's session, or the session alone.
        assert!(matches!(status(call(Some("own-connection-key"), false, true).await.unwrap()), StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN));
        // The session alone reads the joined network's deployments (the
        // Dashboard's read, `auth::JOINED_NETWORK_READS`) and nothing more.
        assert_eq!(status(call(None, true, true).await.unwrap()), StatusCode::OK);
        let plan_with = |key: Option<&str>| {
            let mut request = Request::builder()
                .method("POST")
                .uri("/api/ui/deploy/plan")
                .header("cookie", format!("{cookie}={session}"))
                .header("content-type", "application/json");
            if let Some(key) = key {
                request = request.header("authorization", format!("Bearer {key}"));
            }
            let mut request = request
                .body(axum::body::Body::from(r#"{"model":"missing"}"#))
                .unwrap();
            request
                .extensions_mut()
                .insert(crate::serve::PeerAddr("203.0.113.9:5000".parse().unwrap()));
            request.extensions_mut().insert(crate::registry::CallNetwork(
                crate::memberships::NetworkId::new("scoped-admin"),
            ));
            app.clone().oneshot(request)
        };
        assert!(matches!(status(plan_with(None).await.unwrap()), StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN));
        // Another key is not the operator's.
        assert!(matches!(status(plan_with(Some("member-key-of-someone")).await.unwrap()), StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN));
        // Unnamed, the own network answers as before.
        assert_eq!(status(call(Some("own-connection-key"), true, false).await.unwrap()), StatusCode::OK);
        // The deploy routes take that network's role: an admin there gets
        // past every gate to the planner (which finds nothing to deploy).
        let mut plan = Request::builder()
            .method("POST")
            .uri("/api/ui/deploy/plan")
            .header("cookie", format!("{cookie}={session}"))
            .header("authorization", "Bearer own-connection-key")
            .header("content-type", "application/json")
            .body(axum::body::Body::from(r#"{"model":"missing"}"#))
            .unwrap();
        plan.extensions_mut()
            .insert(crate::serve::PeerAddr("203.0.113.9:5000".parse().unwrap()));
        plan.extensions_mut().insert(crate::registry::CallNetwork(
            crate::memberships::NetworkId::new("scoped-admin"),
        ));
        let planned = app.clone().oneshot(plan).await.unwrap().status();
        assert!(
            !matches!(planned, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
            "the planner refused the scoped admin: {planned}"
        );
        super::http::TEST_MEMBER_STATES.with(|states| states.borrow_mut().clear());
    }

    /// Leaving the worker network resets the demonstration to the own
    /// network's rule, and an unreachable principal stops it after
    /// `DEMO_FAIL_CLOSED_AFTER` ticks unless the node's own variable is set.
    #[test]
    fn the_demo_authorizer_resets_on_leave_and_fails_closed() {
        use crate::webui::network::{DemoAuthorizer, DemoTick, DEMO_FAIL_CLOSED_AFTER};
        let mut a = DemoAuthorizer::default();
        assert_eq!(a.tick(DemoTick::NoWorker, false, true), None);
        assert_eq!(a.tick(DemoTick::Answer(true), false, true), Some(true));
        // Left the worker network: own principal without the variable.
        assert_eq!(a.tick(DemoTick::NoWorker, false, true), Some(false));
        assert_eq!(a.tick(DemoTick::NoWorker, false, true), None);
        let mut a = DemoAuthorizer::default();
        a.tick(DemoTick::Answer(true), false, false);
        assert_eq!(a.tick(DemoTick::NoWorker, true, true), Some(true));
        // Unreachable principal.
        let mut a = DemoAuthorizer::default();
        a.tick(DemoTick::Answer(true), false, true);
        for _ in 1..DEMO_FAIL_CLOSED_AFTER {
            assert_eq!(a.tick(DemoTick::Unreachable, false, true), None);
        }
        assert_eq!(a.tick(DemoTick::Unreachable, false, true), Some(false));
        // An answer resets the count; the node's own variable keeps it open.
        assert_eq!(a.tick(DemoTick::Answer(true), false, true), Some(true));
        let mut a = DemoAuthorizer::default();
        for _ in 0..DEMO_FAIL_CLOSED_AFTER * 2 {
            assert_eq!(a.tick(DemoTick::Unreachable, true, true), None);
        }
    }

    /// A membership's context answers its own network's details, not the
    /// own network's kept in the shared database.
    #[tokio::test]
    async fn a_membership_context_answers_its_network_info() {
        let state = testkit::state_with("demo-node", vec![]).await;
        let mut own = state.auth.read().await.network.clone();
        own.public_name = "Own network".into();
        state.database.save_network_settings(&own).unwrap();
        let member = demo_membership("worked", crate::memberships::RemoteRole::Worker);
        let config = crate::registry::membership_config(&state.auth.read().await.clone(), &member);
        let mut member_state = state.clone();
        member_state.auth = std::sync::Arc::new(tokio::sync::RwLock::new(config));
        let app = Router::new()
            .route(
                "/info",
                axum::routing::get(crate::webui::network_info_for_test),
            )
            .with_state(member_state);
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/info")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            testkit::body_of(response).await["network"]["public_name"],
            "POM-NETWORK"
        );
    }

    /// The local operator lists the memberships, changes one and cannot
    /// leave the own network through them (plan task 6.1).
    #[tokio::test]
    async fn the_local_operator_lists_and_changes_memberships() {
        let state = testkit::state_with("connection-secret", vec![]).await;
        state.auth.write().await.connection_key = "connection-secret".into();
        let own = crate::memberships::NetworkId::of_document(&state.admin_trust.document());
        let app = Router::new()
            .merge(crate::webui::routes())
            .with_state(state.clone())
            .layer(middleware::from_fn_with_state(
                state.clone(),
                require_admin_for_surface,
            ));
        let ask = |method: &str, path: String, body: &str| {
            let mut request = Request::builder()
                .method(method)
                .uri(path)
                .header("authorization", "Bearer connection-secret")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(body.to_string()))
                .unwrap();
            request
                .extensions_mut()
                .insert(crate::serve::PeerAddr("127.0.0.1:1234".parse().unwrap()));
            app.clone().oneshot(request)
        };
        let listed = ask("GET", "/api/ui/memberships".into(), "").await.unwrap();
        assert_eq!(listed.status(), StatusCode::OK);
        let body = testkit::body_of(listed).await;
        assert_eq!(body["own"]["network_id"], own.as_str());
        assert_eq!(body["remote"], json!([]));

        // A visitor membership lists no machine count: a visitor sees a
        // network's models, nothing of its inside.
        state
            .auth
            .write()
            .await
            .memberships
            .remote
            .push(crate::memberships::RemoteMembership {
                network_id: crate::memberships::NetworkId::new("v1"),
                display_name: "Visited".into(),
                role: crate::memberships::RemoteRole::Visitor,
                connection_key: "v-key".into(),
                network: Default::default(),
                bootstrap_nodes: vec![],
                relay_peers: vec![],
                delegated: false,
                quotas: Default::default(),
                joined_at: 0,
                inference_port: None,
                validator: false,
                verify_answers: false,
                asks_per_day: None,
            });
        let listed = ask("GET", "/api/ui/memberships".into(), "").await.unwrap();
        let body = testkit::body_of(listed).await;
        assert_eq!(body["remote"][0]["role"], "visitor");
        assert!(body["remote"][0]["peers"].is_null());

        let unknown = ask(
            "PUT",
            "/api/ui/memberships/ffff0000".into(),
            r#"{"delegated":true}"#,
        )
        .await
        .unwrap();
        assert_eq!(unknown.status(), StatusCode::NOT_FOUND);

        let own_leave = ask(
            "DELETE",
            format!("/api/ui/memberships/{}", own.as_str()),
            "",
        )
        .await
        .unwrap();
        assert_eq!(own_leave.status(), StatusCode::CONFLICT);
        assert_eq!(testkit::body_of(own_leave).await["reason"], "own_network");
    }

    /// A visitor's role is on the admission list, and a member other than
    /// the admins learns it by asking an admin (network key identity spec,
    /// 4.5): it treats the machine as a visitor even when it announces
    /// `worker`, and admitting it did not change the roster.
    #[tokio::test]
    async fn an_admitted_visitor_is_a_visitor_on_every_member_without_touching_the_roster() {
        use crate::webui::RouteScope::ServingMember;
        let mut disguised = testkit::peer("visitor", "visitor", 8091);
        disguised.profile = crate::profile::NodeProfile::Worker;
        // Its own key: the testkit's default one is the network's.
        disguised.pubkey = hex::encode(
            ed25519_dalek::SigningKey::from_bytes(&[31; 32])
                .verifying_key()
                .as_bytes(),
        );
        let principal = testkit::state_with("principal", vec![disguised.clone()]).await;
        let visitor = crate::network_authority::AuthorityPrincipal {
            node_id: "visitor".into(),
            peer_id: String::new(),
            pubkey: disguised.pubkey.clone(),
        };
        let member = testkit::state_with("member", vec![disguised]).await;
        member.network_chat.detach_shared();
        crate::webui::install_member_oracles(&member);
        assert_eq!(
            caller_may_ask(&member, ServingMember, Some(&visitor)).await,
            Err("role_unattested"),
            "the announce alone attests nothing"
        );

        let before = principal.admin_trust.version();
        testkit::admit(&principal, "visitor", crate::config::EnrollmentRole::Visitor);
        assert_eq!(principal.admin_trust.version(), before);

        // The member asks the principal, which answers from its list. The
        // answer decides there even though the machine announced itself a
        // worker.
        let answer = principal
            .network
            .member_status_here("visitor", &visitor.pubkey)
            .await
            .expect("an admin answers");
        assert!(answer.member);
        assert_eq!(answer.role, Some(crate::config::EnrollmentRole::Visitor));
        member.network.note_member_status("visitor", &visitor.pubkey, answer);
        assert_eq!(
            caller_may_ask(&member, ServingMember, Some(&visitor)).await,
            Err("visitor_caller")
        );

        // Another key is another machine, unknown to this node.
        assert_eq!(
            caller_may_ask(
                &member,
                ServingMember,
                Some(&crate::network_authority::AuthorityPrincipal {
                    node_id: "another-node".into(),
                    peer_id: String::new(),
                    pubkey: "another-key".into(),
                })
            )
            .await,
            Err("unknown_caller")
        );
        // The principal answers no for a key that is not the member's.
        assert!(!principal.network.member_status_here("visitor", "another-key").await.unwrap().member);
    }

    /// `/api/transfer/*` serves model files. Every member holds the
    /// connection key, so the key alone - with or without the node-to-node
    /// marker - reaches none of it: a peer signs, the local screen has its
    /// session.
    #[tokio::test]
    async fn the_connection_key_alone_pulls_no_model_file() {
        let state = testkit::state_with("serving", vec![]).await;
        {
            let mut auth = state.auth.write().await;
            auth.connection_key = "connection-secret".into();
            auth.profile = crate::profile::NodeProfile::Worker;
            auth.admin_exposure = crate::config::AdminExposure::Network;
        }
        let app = router_with_surface_gate(&state, &["/api/transfer/download"]);
        let mut bare = Request::get("/api/transfer/download?path=m.gguf")
            .header("authorization", "Bearer connection-secret")
            .body(axum::body::Body::empty())
            .unwrap();
        bare.extensions_mut()
            .insert(crate::serve::PeerAddr("192.0.2.9:1234".parse().unwrap()));
        assert_ne!(
            app.clone().oneshot(bare).await.unwrap().status(),
            StatusCode::OK
        );

        let marked = app
            .oneshot(from_another_node(
                axum::http::Method::GET,
                "/api/transfer/download",
                None,
            ))
            .await
            .unwrap();
        assert_eq!(marked.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            testkit::body_of(marked).await["reason"],
            "signature_required"
        );
    }

    #[tokio::test]
    async fn a_secondary_admin_deploys_and_does_nothing_else() {
        use crate::webui::RouteScope::{AnyAdmin, PrincipalOnly, ServingMember};
        use axum::http::Method;
        // A network with a principal and one secondary admin, seen from a
        // third member that holds the same chain.
        let secondary_node = testkit::state_with_secondary_admin("secondary", vec![]).await;
        let chain = secondary_node.admin_trust.document();
        let secondary = secondary_node.authority_principal.clone();
        let principal = chain.principal();
        let mut member = testkit::state_with("member", vec![]).await;
        member.admin_trust = Arc::new(crate::network_authority::NetworkAuthority::in_memory(chain).unwrap());

        // Between nodes: the secondary's signature opens the deploy routes
        // and a node's routes, and none of the routes that govern the network.
        assert_eq!(
            caller_may_ask(&member, AnyAdmin, Some(&secondary)).await,
            Ok(())
        );
        assert_eq!(
            caller_may_ask(&member, ServingMember, Some(&secondary)).await,
            Ok(())
        );
        assert_eq!(
            caller_may_ask(&member, PrincipalOnly, Some(&secondary)).await,
            Err("principal_required")
        );
        assert_eq!(
            caller_may_ask(&member, PrincipalOnly, Some(&principal)).await,
            Ok(())
        );
        assert!(issuer_is_principal(&member, &principal));
        assert!(!issuer_is_principal(&member, &secondary));

        // On its own screen: the same split.
        let app = Router::new()
            .route(
                "/api/ui/undeploy",
                axum::routing::post(|| async { StatusCode::OK }),
            )
            .route(
                "/api/ui/deploy",
                axum::routing::post(|| async { StatusCode::OK }),
            )
            .route(
                "/api/ui/network/admissions",
                get(|| async { StatusCode::OK }),
            )
            .route(
                "/api/ui/network/settings",
                axum::routing::post(|| async { StatusCode::OK }),
            )
            .route(
                "/admin/nodes/x/promote-admin",
                axum::routing::post(|| async { StatusCode::OK }),
            )
            .route(
                "/admin/nodes/x/block",
                axum::routing::post(|| async { StatusCode::OK }),
            )
            .route(
                "/admin/authority/secondaries/secondary/demote",
                axum::routing::post(|| async { StatusCode::OK }),
            )
            .route(
                "/admin/regenerate-key",
                axum::routing::post(|| async { StatusCode::OK }),
            )
            .with_state(secondary_node.clone())
            .layer(middleware::from_fn_with_state(
                secondary_node.clone(),
                require_admin_for_surface,
            ));
        let ask = |method: Method, path: &'static str| {
            let app = app.clone();
            async move {
                let mut request = Request::builder()
                    .method(method)
                    .uri(path)
                    .body(axum::body::Body::empty())
                    .unwrap();
                request
                    .extensions_mut()
                    .insert(crate::serve::PeerAddr("127.0.0.1:1234".parse().unwrap()));
                app.oneshot(request).await.unwrap().status()
            }
        };
        assert_eq!(ask(Method::POST, "/api/ui/deploy").await, StatusCode::OK);
        assert_eq!(ask(Method::POST, "/api/ui/undeploy").await, StatusCode::OK);
        // Admissions are any admin's: a secondary's decision goes to the
        // principal, which keeps the list.
        assert_eq!(
            ask(Method::GET, "/api/ui/network/admissions").await,
            StatusCode::OK
        );
        for (method, path) in [
            (Method::POST, "/api/ui/network/settings"),
            (Method::POST, "/admin/nodes/x/promote-admin"),
            (Method::POST, "/admin/nodes/x/block"),
            // Not even its own demotion: the chain changes by the principal's hand.
            (
                Method::POST,
                "/admin/authority/secondaries/secondary/demote",
            ),
            (Method::POST, "/admin/regenerate-key"),
        ] {
            assert_eq!(ask(method, path).await, StatusCode::FORBIDDEN, "{path}");
        }
    }

    #[tokio::test]
    async fn a_validator_refuses_to_serve_a_model_even_from_an_admin() {
        let state = testkit::state_with("connection-secret", vec![]).await;
        {
            let mut auth = state.auth.write().await;
            auth.connection_key = "connection-secret".into();
            auth.profile = crate::profile::NodeProfile::Worker;
            auth.validator = true;
        }
        let app = Router::new()
            .route(
                "/api/ui/apply",
                axum::routing::post(|| async { StatusCode::OK }),
            )
            .route(
                "/api/ui/unload",
                axum::routing::post(|| async { StatusCode::OK }),
            )
            .with_state(state.clone())
            .layer(middleware::from_fn_with_state(
                state.clone(),
                require_admin_for_surface,
            ));
        let signed_post = |path: &'static str| {
            let mut request = Request::post(path);
            for (name, value) in state
                .signed_control_headers("POST", path, b"")
                .unwrap()
                .iter()
            {
                request = request.header(name, value);
            }
            let mut request = request.body(axum::body::Body::empty()).unwrap();
            request
                .extensions_mut()
                .insert(crate::serve::PeerAddr("192.0.2.7:1234".parse().unwrap()));
            request
        };
        let refused = app
            .clone()
            .oneshot(signed_post("/api/ui/apply"))
            .await
            .unwrap();
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            testkit::body_of(refused).await["reason"],
            "validator_profile"
        );
        assert_eq!(
            app.oneshot(signed_post("/api/ui/unload"))
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn an_inference_node_refuses_a_model_even_from_an_admin() {
        let state = testkit::state_with("connection-secret", vec![]).await;
        {
            let mut auth = state.auth.write().await;
            auth.connection_key = "connection-secret".into();
            auth.profile = crate::profile::NodeProfile::Visitor;
        }
        let app = Router::new()
            .route(
                "/api/ui/apply",
                axum::routing::post(|| async { StatusCode::OK }),
            )
            .route(
                "/api/transfer/offer",
                axum::routing::post(|| async { StatusCode::OK }),
            )
            .route(
                "/api/ui/unload",
                axum::routing::post(|| async { StatusCode::OK }),
            )
            .with_state(state.clone())
            .layer(middleware::from_fn_with_state(
                state.clone(),
                require_admin_for_surface,
            ));
        let signed_post = |path: &'static str| {
            let mut request = Request::post(path);
            for (name, value) in state
                .signed_control_headers("POST", path, b"")
                .unwrap()
                .iter()
            {
                request = request.header(name, value);
            }
            let mut request = request.body(axum::body::Body::empty()).unwrap();
            request
                .extensions_mut()
                .insert(crate::serve::PeerAddr("192.0.2.7:1234".parse().unwrap()));
            request
        };
        // Signed by the principal itself, and still refused: this machine was
        // admitted for inference only.
        for path in ["/api/ui/apply", "/api/transfer/offer"] {
            let refused = app.clone().oneshot(signed_post(path)).await.unwrap();
            assert_eq!(refused.status(), StatusCode::FORBIDDEN, "{path}");
            assert_eq!(
                testkit::body_of(refused).await["reason"],
                "visitor_profile",
                "{path}"
            );
        }
        // Nothing to hold means nothing to refuse about letting go.
        assert_eq!(
            app.oneshot(signed_post("/api/ui/unload"))
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn an_inference_node_answers_no_other_node_about_its_models() {
        let state = testkit::state_with("visitor", vec![]).await;
        {
            let mut auth = state.auth.write().await;
            auth.connection_key = "connection-secret".into();
            auth.profile = crate::profile::NodeProfile::Visitor;
        }
        let app =
            router_with_surface_gate(&state, &["/api/ui/models", "/api/ui/jobs", "/api/ui/node"]);
        // Another member, by the key every member holds and the node marker.
        for path in ["/api/ui/models", "/api/ui/jobs"] {
            let refused = app
                .clone()
                .oneshot(from_another_node(axum::http::Method::GET, path, None))
                .await
                .unwrap();
            assert_eq!(refused.status(), StatusCode::FORBIDDEN, "{path}");
            assert_eq!(
                testkit::body_of(refused).await["reason"],
                "visitor_private",
                "{path}"
            );
        }
        // What it serves on stays readable to the network.
        assert_eq!(
            app.clone()
                .oneshot(from_another_node(
                    axum::http::Method::GET,
                    "/api/ui/node",
                    None
                ))
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        // A call this node signed itself reads its own models.
        let own = state
            .signed_control_headers("GET", "/api/ui/models", b"")
            .unwrap();
        assert_eq!(
            app.oneshot(from_another_node(
                axum::http::Method::GET,
                "/api/ui/models",
                Some(own)
            ))
            .await
            .unwrap()
            .status(),
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn policy_gets_accept_peer_auth_and_reject_bare_connection_key() {
        let state = testkit::state_with("principal", vec![]).await;
        state.network.set_cluster_logs_enabled(true);
        state.network.set_network_chat_enabled(true);
        let app = Router::new()
            .route(
                crate::cluster_logs_policy::CLUSTER_LOGS_POLICY_PATH,
                get(cluster_logs_policy),
            )
            .route(
                crate::network_chat_policy::NETWORK_CHAT_POLICY_PATH,
                get(network_chat_policy),
            )
            .with_state(state.clone())
            .layer(middleware::from_fn_with_state(
                state.clone(),
                require_admin_for_surface,
            ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let clients = crate::peer_client::PeerClients::new(Duration::from_secs(2));
        let base = format!("http://{address}");
        assert!(crate::cluster_logs_policy::fetch_from_principal_candidates(
            &clients,
            "principal",
            std::slice::from_ref(&base),
            "chave",
            state.authority_signing_key.as_ref(),
            &state.authority_principal,
            state.admin_trust.as_ref(),
            None,
        )
        .await
        .unwrap());
        assert!(crate::network_chat_policy::fetch_from_principal_candidates(
            &clients,
            "principal",
            std::slice::from_ref(&base),
            "chave",
            state.authority_signing_key.as_ref(),
            &state.authority_principal,
            state.admin_trust.as_ref(),
            None,
        )
        .await
        .unwrap());

        for path in [
            crate::cluster_logs_policy::CLUSTER_LOGS_POLICY_PATH,
            crate::network_chat_policy::NETWORK_CHAT_POLICY_PATH,
        ] {
            let bare = clients
                .plain()
                .get(format!("{base}{path}"))
                .bearer_auth("chave")
                .send()
                .await
                .unwrap();
            assert_eq!(bare.status(), StatusCode::FORBIDDEN, "path={path}");
        }
        server.abort();
    }

    #[tokio::test]
    async fn an_admin_profile_without_a_trust_grant_has_no_admin_capability() {
        let mut state = testkit::state_with("connection-secret", vec![]).await;
        state.admin_trust = Arc::new(crate::network_authority::NetworkAuthority::empty());
        {
            let mut auth = state.auth.write().await;
            auth.profile = crate::profile::NodeProfile::Admin;
            auth.connection_key = "connection-secret".into();
        }
        let app = Router::new()
            .route("/admin/authority", get(|| async { StatusCode::OK }))
            .with_state(state.clone())
            .layer(middleware::from_fn_with_state(
                state,
                require_admin_for_surface,
            ));

        let mut request = Request::get("/admin/authority")
            .header("authorization", "Bearer connection-secret")
            .body(axum::body::Body::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(crate::serve::PeerAddr("127.0.0.1:1234".parse().unwrap()));

        let response = app.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    /// A request through the middleware, in the requested profile, with no internal
    /// credential: this is how the operator's browser reaches its own node.
    #[cfg(test)]
    async fn browser_request(
        profile: crate::profile::NodeProfile,
        method: &str,
        path: &str,
    ) -> StatusCode {
        let state = testkit::state_with("connection-secret", vec![]).await;
        {
            let mut auth = state.auth.write().await;
            auth.connection_key = "connection-secret".into();
            auth.profile = profile;
        }
        let app = Router::new()
            .merge(crate::admin::admin_routes())
            .merge(crate::webui::routes())
            .with_state(state.clone())
            .layer(middleware::from_fn_with_state(
                state,
                require_admin_for_surface,
            ));
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", "Bearer connection-secret")
            .header("content-type", "application/json")
            .body(axum::body::Body::from("{}"))
            .unwrap();
        request
            .extensions_mut()
            .insert(crate::serve::PeerAddr("127.0.0.1:1234".parse().unwrap()));
        app.oneshot(request).await.unwrap().status()
    }

    /// The refusal that matters is the profile's. Any other state - the route
    /// existing, the body being acceptable, the database answering - is the handler's business.
    fn refused_by_profile(status: StatusCode) -> bool {
        status == StatusCode::FORBIDDEN
    }

    /// Each route this work reclassified: whoever should reach it does,
    /// and whoever should not stays refused. A single table, so the next
    /// scope change has somewhere to attach.
    #[tokio::test]
    async fn the_reclassified_routes_open_for_the_right_profiles_only() {
        use crate::profile::NodeProfile::{Admin, Visitor, Worker};

        // (method, path, profiles that **get in**)
        let cases: &[(&str, &str, &[crate::profile::NodeProfile])] = &[
            // The `node` Network screen reads the network snapshot.
            ("GET", "/admin/nodes", &[Worker, Admin]),
            // Administering those machines stays with the administrator.
            ("POST", "/admin/nodes/outra/block", &[Admin]),
            ("POST", "/admin/nodes/outra/unblock", &[Admin]),
            ("DELETE", "/admin/nodes/outra", &[Admin]),
            ("POST", "/admin/nodes/outra/promote-admin", &[Admin]),
            // Rotating the cluster key cuts off every other node.
            ("POST", "/admin/regenerate-key", &[Admin]),
            // The API key is the credential of whoever serves `/v1`, and every profile
            // serves - including `infer`, whose footer opens this screen.
            ("GET", "/admin/api-keys", &[Visitor, Worker, Admin]),
            ("POST", "/admin/api-keys", &[Visitor, Worker, Admin]),
            ("DELETE", "/admin/api-keys/abc", &[Visitor, Worker, Admin]),
            // Leaving the network is abdicating one's own post.
            ("POST", "/api/ui/leave", &[Visitor, Worker, Admin]),
            ("POST", "/api/ui/rejoin", &[Visitor, Worker, Admin]),
            // Fixing the announced address describes this very machine.
            (
                "POST",
                "/api/ui/network/advertise-addr",
                &[Visitor, Worker, Admin],
            ),
            // And so does its name.
            (
                "POST",
                "/api/ui/network/node-name",
                &[Visitor, Worker, Admin],
            ),
            // What was not touched stays where it was.
            ("GET", "/api/ui/deployments", &[Worker, Admin]),
            ("GET", "/api/ui/models", &[Worker, Admin]),
        ];

        for (method, path, allowed) in cases {
            for profile in [Visitor, Worker, Admin] {
                let status = browser_request(profile, method, path).await;
                if allowed.contains(&profile) {
                    assert!(
                        !refused_by_profile(status),
                        "{profile} should reach {method} {path}, got {status}"
                    );
                } else {
                    assert!(
                        refused_by_profile(status),
                        "{profile} should not reach {method} {path}, got {status}"
                    );
                }
            }
        }
    }

    /// The relay options belong to whoever runs the machine, an `infer`
    /// included: saving writes this node's own configuration and the next
    /// announce already carries the new offer.
    #[tokio::test]
    async fn an_infer_node_can_save_its_own_address_and_announce_it_next() {
        let _env_lock = crate::config::TEST_ENVIRONMENT_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let state = testkit::state_with("infer-node", vec![]).await;
        {
            let mut auth = state.auth.write().await;
            auth.connection_key = "connection-secret".into();
            auth.profile = crate::profile::NodeProfile::Visitor;
        }
        struct ConfigPathGuard {
            previous: Option<std::ffi::OsString>,
            path: std::path::PathBuf,
        }
        impl Drop for ConfigPathGuard {
            fn drop(&mut self) {
                match &self.previous {
                    Some(previous) => std::env::set_var("POM_CONFIG", previous),
                    None => std::env::remove_var("POM_CONFIG"),
                }
                std::fs::remove_file(&self.path).ok();
            }
        }
        let config_path = std::env::current_dir()
            .unwrap()
            .join(format!(".pom-test-advertise-{}.json", std::process::id()));
        std::fs::remove_file(&config_path).ok();
        let _config_path_guard = ConfigPathGuard {
            previous: std::env::var_os("POM_CONFIG"),
            path: config_path.clone(),
        };
        std::env::set_var("POM_CONFIG", &config_path);
        let expected_address = format!("203.0.113.9:{}", state.network.bind_addr.port());
        let app = Router::new()
            .merge(crate::webui::routes())
            .with_state(state.clone())
            .layer(middleware::from_fn_with_state(
                state.clone(),
                require_admin_for_surface,
            ));

        let mut request = Request::post("/api/ui/network/advertise-addr")
            .header("authorization", "Bearer connection-secret")
            .header("content-type", "application/json")
            .body(axum::body::Body::from(
                r#"{"advertise_addr":"203.0.113.9"}"#,
            ))
            .unwrap();
        request
            .extensions_mut()
            .insert(crate::serve::PeerAddr("127.0.0.1:1234".parse().unwrap()));

        let response = app.oneshot(request).await.unwrap();
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(
            status,
            StatusCode::OK,
            "body={}",
            String::from_utf8_lossy(&body)
        );
        assert_eq!(
            state.auth.read().await.advertise_addr.as_deref(),
            Some(expected_address.as_str())
        );

        let wire = state.network.gossip_announce_bytes(None).unwrap();
        let announce: crate::network::P2PMessage = serde_json::from_slice(&wire).unwrap();
        match announce {
            crate::network::P2PMessage::Announce {
                addr,
                addr_candidates,
                ..
            } => {
                assert_eq!(addr, expected_address);
                assert!(
                    addr_candidates.contains(&expected_address),
                    "candidatos={addr_candidates:?}"
                );
            }
            other => panic!("expected Announce, got {other:?}"),
        }
    }

    /// A network created at first run never shows the setup wizard, so the
    /// My machine screen is where the operator names the machine.
    #[tokio::test]
    async fn the_machine_is_renamed_from_the_screen_without_a_restart() {
        let _env_lock = crate::config::TEST_ENVIRONMENT_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let state = testkit::state_with("infer-node", vec![]).await;
        {
            let mut auth = state.auth.write().await;
            auth.connection_key = "connection-secret".into();
            auth.profile = crate::profile::NodeProfile::Visitor;
        }
        struct ConfigPathGuard {
            previous: Option<std::ffi::OsString>,
        }
        impl Drop for ConfigPathGuard {
            fn drop(&mut self) {
                match &self.previous {
                    Some(previous) => std::env::set_var("POM_CONFIG", previous),
                    None => std::env::remove_var("POM_CONFIG"),
                }
            }
        }
        // A temporary folder, never the working directory: the rename saves
        // the configuration and a late save left the file in the repository.
        let config_dir = tempfile::tempdir().expect("tempdir");
        let config_path = config_dir.path().join("pom.json");
        let _config_path_guard = ConfigPathGuard {
            previous: std::env::var_os("POM_CONFIG"),
        };
        std::env::set_var("POM_CONFIG", &config_path);
        let app = Router::new()
            .merge(crate::webui::routes())
            .with_state(state.clone())
            .layer(middleware::from_fn_with_state(
                state.clone(),
                require_admin_for_surface,
            ));
        let rename = |name: String| {
            let mut request = Request::post("/api/ui/network/node-name")
                .header("authorization", "Bearer connection-secret")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(
                    serde_json::json!({ "node_name": name }).to_string(),
                ))
                .unwrap();
            request
                .extensions_mut()
                .insert(crate::serve::PeerAddr("127.0.0.1:1234".parse().unwrap()));
            app.clone().oneshot(request)
        };

        let response = rename("  Mesa do laboratório  ".into()).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let answer: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(answer["hostname"], "Mesa do laboratório");
        assert_eq!(
            state.auth.read().await.node_name.as_deref(),
            Some("Mesa do laboratório")
        );
        // The peers learn it from the next announce.
        let wire = state.network.gossip_announce_bytes(None).unwrap();
        let announce: serde_json::Value = serde_json::from_slice(&wire).unwrap();
        assert_eq!(announce["hostname"], "Mesa do laboratório");

        let response = rename("x".repeat(65)).await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(state.network.hostname(), "Mesa do laboratório");

        // An empty name gives the machine its system hostname back.
        let response = rename(String::new()).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let answer: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(answer["node_name"].is_null());
        assert_eq!(state.auth.read().await.node_name, None);
        assert_eq!(
            state.network.hostname(),
            crate::sysmon::sample().await.hostname
        );
    }

    #[tokio::test]
    async fn the_relay_options_are_saved_and_applied_without_a_restart() {
        let _env_lock = crate::config::TEST_ENVIRONMENT_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let state = testkit::state_with("infer-node", vec![]).await;
        {
            let mut auth = state.auth.write().await;
            auth.connection_key = "connection-secret".into();
            auth.profile = crate::profile::NodeProfile::Visitor;
        }
        struct ConfigPathGuard {
            previous: Option<std::ffi::OsString>,
            path: std::path::PathBuf,
        }
        impl Drop for ConfigPathGuard {
            fn drop(&mut self) {
                match &self.previous {
                    Some(previous) => std::env::set_var("POM_CONFIG", previous),
                    None => std::env::remove_var("POM_CONFIG"),
                }
                std::fs::remove_file(&self.path).ok();
            }
        }
        let config_path = std::env::current_dir()
            .unwrap()
            .join(format!(".pom-test-relay-{}.json", std::process::id()));
        std::fs::remove_file(&config_path).ok();
        let _config_path_guard = ConfigPathGuard {
            previous: std::env::var_os("POM_CONFIG"),
            path: config_path.clone(),
        };
        std::env::set_var("POM_CONFIG", &config_path);
        let app = Router::new()
            .merge(crate::webui::routes())
            .with_state(state.clone())
            .layer(middleware::from_fn_with_state(
                state.clone(),
                require_admin_for_surface,
            ));
        // The internet reaches this node: by default it relays for its
        // cluster and lets files cross. It is an admin, as the policy round
        // would mark it: only an admin relays for the members.
        state.network.relay_gate().set_reachable(true);
        state.network.relay_gate().set_admin(true);
        assert_eq!(
            state.network.relay_gate().offer(),
            Some(crate::network::RelayOffer {
                transfers: true,
                url: None,
                anonymous: false
            })
        );

        let mut request = Request::post("/api/ui/network/relay")
            .header("authorization", "Bearer connection-secret")
            .header("content-type", "application/json")
            .body(axum::body::Body::from(
                r#"{"everyone":false,"cluster":true,"transfers":false}"#,
            ))
            .unwrap();
        request
            .extensions_mut()
            .insert(crate::serve::PeerAddr("127.0.0.1:1234".parse().unwrap()));
        let response = app.oneshot(request).await.unwrap();
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(
            status,
            StatusCode::OK,
            "body={}",
            String::from_utf8_lossy(&body)
        );
        let answer: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(answer["transfers"], false);
        assert_eq!(answer["serving"], true);
        // A worker of a network with no admission is no public admin.
        assert_eq!(answer["public_role"], false);

        assert!(!state.auth.read().await.relay.transfers);
        let wire = state.network.gossip_announce_bytes(None).unwrap();
        match serde_json::from_slice(&wire).unwrap() {
            crate::network::P2PMessage::Announce { relay, .. } => {
                assert_eq!(
                    relay,
                    Some(crate::network::RelayOffer {
                        transfers: false,
                        url: None,
                        anonymous: false
                    })
                );
            }
            other => panic!("expected Announce, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn an_authenticated_unknown_admin_mutation_reaches_the_404_fallback() {
        let state = testkit::state_with("admin-node", vec![]).await;
        {
            let mut auth = state.auth.write().await;
            auth.connection_key = "connection-secret".into();
            auth.profile = crate::profile::NodeProfile::Admin;
        }
        let app = Router::new()
            .merge(crate::admin::admin_routes())
            .merge(crate::webui::routes())
            .merge(crate::webapp::routes())
            .with_state(state.clone())
            .layer(middleware::from_fn_with_state(
                state,
                require_admin_for_surface,
            ));

        let mut request = Request::post("/admin/not-a-real-route")
            .header("authorization", "Bearer connection-secret")
            .body(axum::body::Body::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(crate::serve::PeerAddr("127.0.0.1:1234".parse().unwrap()));

        assert_eq!(
            app.oneshot(request).await.unwrap().status(),
            StatusCode::NOT_FOUND
        );
    }

    /// Leaving is abdicating; telling **another** machine to leave is an administrator's act.
    /// Without this lock, the route's wider scope would give any node the power
    /// to expel a peer - the relay travels with the internal credential, which the
    /// target does not judge by the profile of whoever asked.
    #[tokio::test]
    async fn only_an_administrator_takes_another_machine_off_the_network() {
        use crate::profile::NodeProfile::{Visitor, Worker};

        for profile in [Visitor, Worker] {
            let state = testkit::state_with("connection-secret", vec![]).await;
            {
                let mut auth = state.auth.write().await;
                auth.connection_key = "connection-secret".into();
                auth.profile = profile;
            }
            let app = Router::new()
                .merge(crate::webui::routes())
                .with_state(state.clone())
                .layer(middleware::from_fn_with_state(
                    state,
                    require_admin_for_surface,
                ));
            let mut request = Request::builder()
                .method("POST")
                .uri("/api/ui/leave")
                .header("authorization", "Bearer connection-secret")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(r#"{"node_id":"outra-maquina"}"#))
                .unwrap();
            request
                .extensions_mut()
                .insert(crate::serve::PeerAddr("127.0.0.1:1234".parse().unwrap()));

            let response = app.oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "perfil={profile}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(
                body["error"],
                "only an administrator removes another machine from the network"
            );
        }
    }

    /// The refusal phrase is for the person and changes with the language; the browser
    /// needs a stable value to know that the administrative session
    /// ended and go back to the gate, instead of printing the raw 401 inside the screen.
    #[tokio::test]
    async fn a_dead_administrative_session_names_itself_to_the_browser() {
        let state = testkit::state_with("connection-secret", vec![]).await;
        {
            let mut auth = state.auth.write().await;
            auth.profile = crate::profile::NodeProfile::Worker;
            auth.admin_exposure = crate::config::AdminExposure::Network;
            auth.admin_access_token =
                Some(crate::auth::hash_admin_password("person-secret").unwrap());
        }
        let app = Router::new()
            .merge(crate::webui::routes())
            .with_state(state.clone())
            .layer(middleware::from_fn_with_state(
                state,
                require_admin_for_surface,
            ));

        let mut without = Request::get("/api/ui/paths")
            .body(axum::body::Body::empty())
            .unwrap();
        without
            .extensions_mut()
            .insert(crate::serve::PeerAddr("192.0.2.7:1234".parse().unwrap()));
        let response = app.clone().oneshot(without).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            response
                .headers()
                .get(crate::auth::ADMIN_ERROR_HEADER)
                .unwrap(),
            crate::auth::ADMIN_ERROR_MISSING_TOKEN
        );

        let mut wrong = Request::get("/api/ui/paths")
            .header(crate::auth::ADMIN_ACCESS_TOKEN_HEADER, "outra-coisa")
            .body(axum::body::Body::empty())
            .unwrap();
        wrong
            .extensions_mut()
            .insert(crate::serve::PeerAddr("192.0.2.7:1234".parse().unwrap()));
        let response = app.oneshot(wrong).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            response
                .headers()
                .get(crate::auth::ADMIN_ERROR_HEADER)
                .unwrap(),
            crate::auth::ADMIN_ERROR_INVALID_TOKEN
        );
    }

    /// The connection key comes back to `/api/ui/node`: the "Connection Key" screen
    /// shows it and the browser keeps it to authenticate what requires
    /// `ConnectionAuth`. Without it, that screen read `undefined.length`.
    #[tokio::test]
    async fn the_node_view_carries_the_connection_key_for_the_operator_browser() {
        let state = testkit::state_with("connection-secret", vec![]).await;
        state.auth.write().await.connection_key = "connection-secret".into();
        let app = Router::new()
            .merge(crate::webui::routes())
            .with_state(state.clone())
            .layer(middleware::from_fn_with_state(
                state,
                require_admin_for_surface,
            ));

        let mut request = Request::get("/api/ui/node")
            .body(axum::body::Body::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(crate::serve::PeerAddr("127.0.0.1:1234".parse().unwrap()));
        let response = app.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["connection_key"], "connection-secret");
    }

    #[tokio::test]
    async fn each_profile_reaches_its_scope_and_gets_an_explicit_refusal() {
        let cases = [
            (
                crate::profile::NodeProfile::Visitor,
                "/api/ui/infer/heads",
                "/api/ui/models",
            ),
            (
                crate::profile::NodeProfile::Worker,
                "/api/ui/models",
                "/api/ui/access",
            ),
            (
                crate::profile::NodeProfile::Admin,
                "/api/ui/access",
                "/api/setup/save",
            ),
        ];

        for (profile, allowed_path, refused_path) in cases {
            let state = testkit::state_with("profile-test", vec![]).await;
            state.auth.write().await.profile = profile;
            let app = Router::new()
                .route(allowed_path, get(|| async { StatusCode::OK }))
                .route(refused_path, get(|| async { StatusCode::OK }))
                .with_state(state.clone())
                .layer(middleware::from_fn_with_state(
                    state,
                    require_admin_for_surface,
                ));

            let mut allowed_request = Request::get(allowed_path)
                .body(axum::body::Body::empty())
                .unwrap();
            allowed_request
                .extensions_mut()
                .insert(crate::serve::PeerAddr("127.0.0.1:1234".parse().unwrap()));
            let allowed = app.clone().oneshot(allowed_request).await.unwrap();
            assert_eq!(allowed.status(), StatusCode::OK, "perfil={profile}");

            let mut refused_request = Request::get(refused_path)
                .body(axum::body::Body::empty())
                .unwrap();
            refused_request
                .extensions_mut()
                .insert(crate::serve::PeerAddr("127.0.0.1:1234".parse().unwrap()));
            let refused = app.oneshot(refused_request).await.unwrap();
            assert_eq!(refused.status(), StatusCode::FORBIDDEN, "perfil={profile}");
            let body = axum::body::to_bytes(refused.into_body(), usize::MAX)
                .await
                .unwrap();
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["error"], "profile not authorized for this route");
            assert_eq!(body["path"], refused_path);
            assert_eq!(body["profile"], profile.to_string());
        }
    }

    #[tokio::test]
    async fn a_valid_admin_token_mints_a_server_session_used_on_the_next_request() {
        let state = testkit::state_with("cluster-secret", vec![]).await;
        state.auth.write().await.profile = crate::profile::NodeProfile::Admin;
        {
            let mut cfg = state.auth.write().await;
            cfg.admin_exposure = crate::config::AdminExposure::Network;
            cfg.admin_access_token =
                Some(crate::auth::hash_admin_password("person-secret").unwrap());
        }
        let app: Router = Router::new()
            .route("/api/ui/new-admin-endpoint", get(|| async { "admin" }))
            .with_state(state.clone())
            .layer(middleware::from_fn_with_state(
                state,
                require_admin_for_surface,
            ));

        let mut login = Request::builder()
            .uri("/api/ui/new-admin-endpoint")
            .header(crate::auth::ADMIN_ACCESS_TOKEN_HEADER, "person-secret")
            .body(axum::body::Body::empty())
            .unwrap();
        login
            .extensions_mut()
            .insert(crate::serve::PeerAddr("192.0.2.7:1234".parse().unwrap()));
        login
            .extensions_mut()
            .insert(crate::serve::TransportSecurity(true));
        let login_response = app.clone().oneshot(login).await.unwrap();
        assert_eq!(login_response.status(), StatusCode::OK);
        let cookies: Vec<String> = login_response
            .headers()
            .get_all(axum::http::header::SET_COOKIE)
            .iter()
            .map(|value| value.to_str().unwrap().to_string())
            .collect();
        assert_eq!(cookies.len(), 5);
        assert!(cookies.iter().any(|cookie| cookie.contains("Path=/api/ui")));
        assert!(cookies.iter().any(|cookie| cookie.contains("Path=/mcp")));
        assert!(cookies
            .iter()
            .any(|cookie| cookie.contains("Path=/api/transfer")));
        assert!(cookies.iter().any(|cookie| cookie.contains("Path=/admin")));
        assert!(cookies
            .iter()
            .any(|cookie| cookie.contains("Path=/admin-ui")));
        assert!(cookies.iter().all(|cookie| cookie.contains("; Secure")));
        assert!(cookies.iter().all(|cookie| cookie.starts_with("__Secure-")));
        let cookie = cookies[0].split(';').next().unwrap().to_string();

        let next_request = |tls: bool| {
            let mut request = Request::builder()
                .uri("/api/ui/new-admin-endpoint")
                .header(axum::http::header::COOKIE, cookie.clone())
                .body(axum::body::Body::empty())
                .unwrap();
            request
                .extensions_mut()
                .insert(crate::serve::PeerAddr("192.0.2.7:1234".parse().unwrap()));
            request
                .extensions_mut()
                .insert(crate::serve::TransportSecurity(tls));
            request
        };
        let next_response = app.clone().oneshot(next_request(true)).await.unwrap();
        assert_eq!(next_response.status(), StatusCode::OK);
        // The TLS session is not read over plain HTTP, which keeps its own cookie.
        let plain_response = app.oneshot(next_request(false)).await.unwrap();
        assert_eq!(plain_response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn regenerating_the_token_or_returning_to_local_mode_rejects_the_old_session() {
        let state = testkit::state_with("cluster-secret", vec![]).await;
        state.auth.write().await.profile = crate::profile::NodeProfile::Admin;
        {
            let mut cfg = state.auth.write().await;
            cfg.admin_exposure = crate::config::AdminExposure::Network;
            cfg.admin_access_token =
                Some(crate::auth::hash_admin_password("person-secret").unwrap());
        }
        let app: Router = Router::new()
            .route("/api/ui/new-admin-endpoint", get(|| async { "admin" }))
            .with_state(state.clone())
            .layer(middleware::from_fn_with_state(
                state.clone(),
                require_admin_for_surface,
            ));

        async fn token_login(app: &Router) -> String {
            let mut request = Request::builder()
                .uri("/api/ui/new-admin-endpoint")
                .header(crate::auth::ADMIN_ACCESS_TOKEN_HEADER, "person-secret")
                .body(axum::body::Body::empty())
                .unwrap();
            request
                .extensions_mut()
                .insert(crate::serve::PeerAddr("192.0.2.7:1234".parse().unwrap()));
            let response = app.clone().oneshot(request).await.unwrap();
            response
                .headers()
                .get(axum::http::header::SET_COOKIE)
                .unwrap()
                .to_str()
                .unwrap()
                .split(';')
                .next()
                .unwrap()
                .to_string()
        }

        async fn with_cookie(app: &Router, cookie: &str) -> StatusCode {
            let mut request = Request::builder()
                .uri("/api/ui/new-admin-endpoint")
                .header(axum::http::header::COOKIE, cookie)
                .body(axum::body::Body::empty())
                .unwrap();
            request
                .extensions_mut()
                .insert(crate::serve::PeerAddr("192.0.2.7:1234".parse().unwrap()));
            app.clone().oneshot(request).await.unwrap().status()
        }

        let cookie = token_login(&app).await;
        assert_eq!(with_cookie(&app, &cookie).await, StatusCode::OK);
        state.auth.write().await.admin_access_token =
            Some(crate::auth::hash_admin_password("new-secret").unwrap());
        assert_eq!(with_cookie(&app, &cookie).await, StatusCode::UNAUTHORIZED);

        state.auth.write().await.admin_access_token =
            Some(crate::auth::hash_admin_password("person-secret").unwrap());
        let cookie = token_login(&app).await;
        state.auth.write().await.admin_exposure = crate::config::AdminExposure::Localhost;
        assert_eq!(with_cookie(&app, &cookie).await, StatusCode::FORBIDDEN);
    }

    #[test]
    fn administrative_namespace_is_default_restricted() {
        assert!(is_admin_surface_path("/api/ui/new-route"));
        assert!(is_admin_surface_path("/admin/new-route"));
        assert!(is_admin_surface_path("/"));
        assert!(is_admin_surface_path("/assets/app.js"));
        assert!(!is_admin_surface_path("/api/access"));
        assert!(!is_admin_surface_path("/v1/prefill"));
    }

    #[tokio::test]
    async fn occupied_gateway_port_is_reported_before_starting_the_router() {
        let listener = tokio::net::TcpListener::bind("[::]:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let error = ensure_gateway_port_available(port, None)
            .await
            .expect_err("the busy port must fail");
        assert!(error.to_string().contains(&port.to_string()));
    }

    #[test]
    fn stop_matcher_holds_a_suffix_that_is_a_stop_prefix() {
        let mut matcher = StopMatcher::new(vec!["<END>".to_string()]);

        assert_eq!(
            matcher.feed("answer<").text,
            "answer",
            "the possible prefix must stay buffered"
        );
        assert_eq!(matcher.feed("EN").text, "");
        let matched = matcher.feed("D>ignored");
        assert_eq!(matched.text, "");
        assert_eq!(matched.matched.as_deref(), Some("<END>"));
        assert_eq!(matcher.feed("after").text, "");
    }

    #[test]
    fn stop_matcher_emits_text_before_a_stop_and_flushes_unmatched_suffix() {
        let mut matcher = StopMatcher::new(vec!["STOP".to_string()]);

        assert_eq!(matcher.feed("abcST").text, "abc");
        assert_eq!(matcher.finish(), "ST");

        let mut matcher = StopMatcher::new(vec!["STOP".to_string()]);
        assert_eq!(matcher.feed("abcST").text, "abc");
        assert_eq!(matcher.feed("ill").text, "STill");
        assert_eq!(matcher.finish(), "");
    }

    #[test]
    fn stop_matcher_preserves_utf8_boundaries_and_flushes_at_end() {
        let mut matcher = StopMatcher::new(vec!["fim".to_string()]);

        assert_eq!(matcher.feed("olá f").text, "olá ");
        assert_eq!(matcher.feed("oi").text, "foi");
        assert_eq!(matcher.finish(), "");

        let mut unicode = StopMatcher::new(vec!["終".to_string()]);
        assert_eq!(unicode.feed("pré").text, "pré");
        let emission = unicode.feed("終depois");
        assert_eq!(emission.text, "");
        assert_eq!(emission.matched.as_deref(), Some("終"));
    }

    #[test]
    fn stop_matcher_uses_the_earliest_match_and_normalizes_requests() {
        let mut matcher = StopMatcher::new(vec![
            "DONE".to_string(),
            "DONE".to_string(),
            "END".to_string(),
            String::new(),
        ]);

        let emission = matcher.feed("prefixENDsuffix");
        assert_eq!(emission.text, "prefix");
        assert_eq!(emission.matched.as_deref(), Some("END"));
    }

    #[test]
    fn openai_stop_input_accepts_one_string_or_a_list() {
        let one: StopInput = serde_json::from_str(r#""END""#).unwrap();
        let many: StopInput = serde_json::from_str(r#"["END","DONE"]"#).unwrap();

        assert_eq!(one.into_vec(), vec!["END"]);
        assert_eq!(many.into_vec(), vec!["END", "DONE"]);
    }

    /// The budget requested by the client is validated here; effective capacity and
    /// context are resolved from the active runtime.
    #[test]
    fn api_generate_max_tokens_defaults_accepts_and_rejects_zero_only() {
        let absent: GenerateRequest = serde_json::from_str(r#"{"prompt":"oi"}"#).unwrap();
        let requested: GenerateRequest =
            serde_json::from_str(r#"{"prompt":"oi","max_tokens":64}"#).unwrap();
        let excessive: GenerateRequest =
            serde_json::from_str(r#"{"prompt":"oi","max_tokens":513}"#).unwrap();

        assert_eq!(resolve_request_max_tokens(absent.max_tokens), Ok(512));
        assert_eq!(resolve_request_max_tokens(requested.max_tokens), Ok(64));
        assert_eq!(resolve_request_max_tokens(excessive.max_tokens), Ok(513));
    }

    #[test]
    fn api_generate_max_tokens_rejects_zero_instead_of_silently_clamping() {
        assert_eq!(
            resolve_request_max_tokens(Some(0)),
            Err("max_tokens must be greater than zero".into())
        );
    }

    #[test]
    fn output_budget_counts_the_first_token_returned_by_prefill() {
        assert_eq!(remaining_generation_steps(64, 1), 63);
        assert_eq!(remaining_generation_steps(1, 1), 0);
        assert_eq!(remaining_generation_steps(64, 64), 0);
    }

    #[test]
    fn the_output_budget_stops_at_the_session_window() {
        let budget = OutputBudget {
            total: 50_000,
            leg: 1_024,
        };
        // Real prompt larger than estimated: the total shrinks to the window.
        let windowed = budget.within_session_window(Some(150_016), 140_000);
        assert_eq!(
            windowed,
            OutputBudget {
                total: 10_016,
                leg: 1_024
            }
        );
        // More room than requested: nothing changes.
        assert_eq!(budget.within_session_window(Some(150_016), 1_000), budget);
        // Full window: only the token that came with the prefill is left.
        assert_eq!(
            budget.within_session_window(Some(150_016), 150_016),
            OutputBudget { total: 1, leg: 1 }
        );
        // With no known capacity, the budget stays as it was.
        assert_eq!(budget.within_session_window(None, 150_016), budget);
        // And the usual loop ends with `length` when it reaches the total.
        assert_eq!(
            generation_finish_reason(windowed.total, windowed.total, false),
            Some("length")
        );
    }

    #[test]
    fn generation_finish_reason_prioritizes_the_effective_limit() {
        assert_eq!(generation_finish_reason(4000, 4000, true), Some("length"));
        assert_eq!(generation_finish_reason(4000, 3640, true), Some("stop"));
        assert_eq!(generation_finish_reason(4000, 3640, false), None);
    }

    #[test]
    fn normal_api_generate_responses_keep_the_existing_shape() {
        let response = GenerateResponse {
            payment: None,
            response: "ok".into(),
            source: "pipeline:head".into(),
            tokens_generated: 1,
            tokens_per_sec: 1.0,
            duration_ms: 1,
            timings: None,
            stop_sequence: None,
            finish_reason: None,
            partial: false,
            trace: None,
        };
        let value = serde_json::to_value(response).unwrap();
        assert!(!value.as_object().unwrap().contains_key("finish_reason"));
        assert!(!value.as_object().unwrap().contains_key("partial"));
    }

    #[test]
    fn audit_status_distinguishes_length_from_transport_partial() {
        let summary = |finish_reason: Option<&str>, partial: bool| GenSummary {
            payment: None,
            metering_bundle: None,
            stamp: None,
            source: "pipeline:node-a".into(),
            tokens_generated: 4000,
            reasoning_tokens: 0,
            tokens_per_sec: 1.0,
            duration_ms: 1,
            timings: timing_metrics(1, 1, 1, 1, 4000),
            partial,
            error: None,
            finish_reason: finish_reason.map(str::to_owned),
            stop_sequence: None,
            legs: 1,
            trace: None,
        };

        assert_eq!(
            audit_status_for_summary(&summary(Some("length"), false)),
            "incomplete"
        );
        assert_eq!(audit_status_for_summary(&summary(None, true)), "partial");
        assert_eq!(
            audit_status_for_summary(&summary(Some("stop"), false)),
            "ok"
        );

        // A typed decision always stops at its single token: that is `ok`.
        let mut decision = summary(Some("length"), false);
        let mut trace = crate::prefill::RequestTrace::new("qwen", &[("node-a", 0, 15)]);
        trace.jev = Some(json!({"enabled": true}));
        decision.trace = Some(trace);
        assert_eq!(audit_status_for_summary(&decision), "ok");
        decision.partial = true;
        assert_eq!(audit_status_for_summary(&decision), "partial");
    }

    /// The announced address has to win over the LAN IP. This entry travels
    /// inside `next_hops`, and a hop at another site that receives `192.168.x.y`
    /// dials an address that does not exist for it - the request dies without
    /// getting anywhere, and only when this node is NOT the head of the pipeline.
    #[test]
    fn an_advertised_address_beats_the_lan_ip_for_the_self_entry() {
        assert_eq!(
            self_dial_host(
                Some("[2804:d55:5579:1000:89f3:3f94:7c07:e183]".into()),
                Some("192.168.100.138".into()),
            ),
            "[2804:d55:5579:1000:89f3:3f94:7c07:e183]",
        );
    }

    /// Without an announced address the LAN IP still holds: in a single-network
    /// cluster only it is reachable, and loopback would not be.
    #[test]
    fn without_an_advertised_address_the_lan_ip_is_kept() {
        assert_eq!(
            self_dial_host(None, Some("192.168.100.138".into())),
            "192.168.100.138",
        );
        assert_eq!(self_dial_host(None, None), "127.0.0.1");
    }

    /// The self-entry `.addr` uses the same address precedence as Announce:
    /// explicit pin, current public local address, then peer observation.
    #[tokio::test]
    async fn the_self_entry_address_picks_up_an_observed_public_address() {
        let state = crate::gateway::testkit::state_with("eu", vec![]).await;
        state.network.set_observed_addr("203.0.113.5:9999");

        let peers = state.all_peers().await;
        let me = peers
            .iter()
            .find(|p| p.node_id == "eu")
            .expect("self entry");

        let expected_host = state
            .network
            .effective_host()
            .expect("self entry has an effective host");
        assert!(
            me.addr.starts_with(&format!("{expected_host}:")),
            "self entry addr should use the effective host, got {}",
            me.addr
        );
    }

    #[test]
    fn token_estimate_is_pessimistic() {
        // 3 chars per token errs high, which is what a crash guard needs.
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens("abc"), 1);
        assert_eq!(estimate_tokens("abcd"), 2);
        assert_eq!(estimate_tokens(&"a".repeat(3000)), 1000);
    }

    #[test]
    fn token_estimate_counts_characters_not_bytes() {
        // Accented Portuguese must not inflate the count through UTF-8 bytes.
        assert_eq!(estimate_tokens("ção"), 1);
    }

    #[test]
    fn prompt_over_capacity_is_rejected_without_local_runtime_config() {
        let prompt = "a".repeat(30_289);
        let error = prompt_budget_error_of(7_000, 200, &prompt)
            .expect("a prompt above the peer capacity must be refused");

        assert!(error.contains("Prompt too large"));
        assert!(error.contains("~10097"));
        assert!(error.contains("limit of 6800"));
        assert!(error.contains("Increase n_ctx"));
    }

    /// Reproduction of the 2026-09-08 defect on ksia, end to end: a gateway
    /// **with no local model** receives a 30 thousand character prompt for a
    /// model that only the peer serves. Before, admission only existed when there was
    /// a local config, the prompt went on to prefill and the peer's decode aborted
    /// the whole process in `ggml-cuda.cu` with `CUDA error: out of memory`.
    /// Now the capacity announced by the peer refuses before any weight is
    /// touched, and the node stays up.
    #[tokio::test]
    async fn a_gateway_without_a_local_model_refuses_a_prompt_above_the_peer_capacity() {
        let mut peer = testkit::peer("peer-gpu", "ksia", 39_991);
        peer.model = "ornith".into();
        peer.inference_port = Some(39_992);
        peer.total_layers = 32;
        peer.end_layer = 31;
        let state = testkit::state_with("gateway", vec![peer]).await;
        assert!(
            state.runtime.config().await.is_none(),
            "this gateway cannot have a local model, otherwise the test covers the old path"
        );

        let error = crate::gateway::generate_blocking_with_stops(
            "/api/generate",
            crate::reqlog::Caller::operator(),
            crate::gateway::GenerationInput {
                shared_prefix: Default::default(),
                probe: None,
                state,
                inference_token: "test-api-key".into(),
                model: "ornith".into(),
                prompt: "a".repeat(30_289),
                images: Vec::new(),
                chat_template: false,
                thinking_enabled: true,
                budget: crate::gateway::OutputBudget::single(200),
                stops: Vec::new(),
                cache_key: None,
                preferred_head: None,
                request_details: serde_json::json!({}),
                trace_id: None,
            },
        )
        .await
        .expect_err("a prompt above the peer capacity must be refused");

        assert!(
            error.contains("Prompt too large"),
            "the refusal must be the actionable message, and not a transport failure: {error}"
        );
        assert!(error.contains("Increase n_ctx"), "{error}");
    }

    #[test]
    fn rate_is_zero_for_an_instant_generation() {
        assert_eq!(rate(10, 0.0), 0.0);
        assert!((rate(10, 2.0) - 5.0).abs() < 1e-9);
    }

    #[test]
    fn timing_metrics_separates_normal_prefill_from_generation_and_total() {
        let timings = timing_metrics(2_000, 1_200, 1_000, 500, 20);

        assert_eq!(timings.ttft_ms, 1_200);
        assert_eq!(timings.prefill_ms, 1_000);
        assert_eq!(timings.prefill_tokens, 500);
        assert_eq!(timings.generation_ms, 800);
        assert_eq!(timings.generation_tokens, 20);
        assert_eq!(timings.prefill_tokens_per_sec, Some(500.0));
        assert_eq!(timings.generation_tokens_per_sec, Some(25.0));
        assert_eq!(timings.total_ms, 2_000);
        assert_eq!(timings.total_tokens_per_sec, 10.0);
    }

    #[test]
    fn timing_metrics_reserves_independent_server_engine_and_client_ttft() {
        let timings = timing_metrics(2_000, 1_200, 1_000, 500, 20);

        assert_eq!(timings.server_ttft_ms, None);
        assert_eq!(timings.engine_ttft_ms, None);
        assert_eq!(timings.client_ttft_ms, None);
    }

    #[test]
    fn timing_metrics_does_not_divide_by_zero_after_full_prefix_reuse() {
        let timings = timing_metrics(1_000, 400, 0, 0, 12);

        assert_eq!(timings.prefill_tokens_per_sec, None);
        assert_eq!(timings.generation_ms, 600);
        assert_eq!(timings.generation_tokens_per_sec, Some(20.0));
    }

    #[test]
    fn timing_metrics_uses_the_aggregate_prefill_for_multiple_chunks() {
        let timings = timing_metrics(3_500, 2_000, 1_800, 900, 30);

        assert_eq!(timings.prefill_tokens, 900);
        assert_eq!(timings.prefill_ms, 1_800);
        assert_eq!(timings.prefill_tokens_per_sec, Some(500.0));
    }

    #[test]
    fn timing_metrics_keeps_a_single_output_token_unmeasurable_when_instant() {
        let timings = timing_metrics(900, 900, 700, 100, 1);

        assert_eq!(timings.generation_ms, 0);
        assert_eq!(timings.generation_tokens_per_sec, None);
    }

    #[test]
    fn generation_speed_does_not_change_with_prompt_size() {
        let short_prompt = timing_metrics(1_000, 700, 650, 20, 14);
        let long_prompt = timing_metrics(2_000, 1_700, 1_650, 2_000, 14);

        assert_eq!(short_prompt.generation_ms, long_prompt.generation_ms);
        assert_eq!(
            short_prompt.generation_tokens_per_sec,
            long_prompt.generation_tokens_per_sec
        );
        assert_ne!(short_prompt.prefill_tokens, long_prompt.prefill_tokens);
    }
}

#[cfg(test)]
mod budget_tests {
    use super::*;
    use crate::runtime::NodeConfig;

    /// The reproduction of the defect, in the form of an equation: the deployment **cannot**
    /// decide anymore how much the whole request generates. That was exactly what
    /// returned 1000 tokens to whoever asked for 4000, silently.
    #[test]
    fn the_deployment_ceiling_bounds_a_leg_and_no_longer_bounds_the_request() {
        let limit = output_token_limit(4_000, Some(1_000), Some(200_000), 18);
        assert_eq!(limit.requested, 4_000);
        assert_eq!(limit.deployment, Some(1_000));
        assert_eq!(
            limit.effective, 4_000,
            "the client receives what it asked for"
        );
        assert_eq!(limit.leg, 1_000, "one backend generation stays at 1000");
        assert!(!limit.was_clamped());
        assert!(limit.continuation_possible());
        assert_eq!(limit.effective.div_ceil(limit.leg), 4, "quatro pernas");
    }

    /// The context that remains still tightens without refusing - it comes from an
    /// **estimate** of the prompt, and refusing by estimate would reject a valid
    /// request. `x_pom` tells the truth (`was_clamped`), which is the right channel
    /// for an approximate number.
    #[test]
    fn the_remaining_context_still_clamps_because_it_is_an_estimate() {
        let limit = output_token_limit(50_000, Some(32_768), Some(40_000), 39_000);
        assert_eq!(limit.context_available, Some(1_000));
        assert_eq!(limit.effective, 1_000);
        assert_eq!(limit.leg, 1_000, "the leg never exceeds the total");
        assert!(!limit.continuation_possible());
        assert!(limit.was_clamped());
    }

    #[test]
    fn requested_client_limit_is_effective_when_it_fits_under_every_ceiling() {
        let limit = output_token_limit(4_000, Some(32_768), Some(100_000), 2_000);
        assert_eq!(limit.requested, 4_000);
        assert_eq!(limit.effective, 4_000);
        assert_eq!(limit.leg, 4_000);
        assert!(!limit.continuation_possible());
        assert!(!limit.was_clamped());
    }

    #[test]
    fn output_limit_preserves_the_requested_value_when_no_deployment_is_loaded() {
        let limit = output_token_limit(8_192, None, None, 0);
        assert_eq!(limit.effective, 8_192);
        assert_eq!(limit.leg, 8_192);
        assert!(!limit.was_clamped());
    }

    #[test]
    fn output_limit_contract_has_no_removed_absolute_capacity_field() {
        let limit = output_token_limit(32_000, Some(32_000), Some(100_000), 0);
        let value = serde_json::to_value(limit).unwrap();
        let fields = value.as_object().expect("serialized output limits");
        let legacy_field = ["absolute", "max", "tokens"].join("_");

        assert_eq!(fields.len(), 5);
        assert!(!fields.contains_key(&legacy_field));
    }

    #[test]
    fn output_limit_reports_no_capacity_when_the_prompt_fills_the_context() {
        let limit = output_token_limit(32_768, Some(32_768), Some(10_000), 10_000);
        assert_eq!(limit.effective, 0);
        assert!(limit.was_clamped());
        assert!(limit
            .rejection_reason()
            .unwrap()
            .contains("whole available context"));
    }

    #[test]
    fn a_deployment_that_cannot_generate_is_still_a_refusal_not_a_silent_cut() {
        let limit = output_token_limit(4_000, Some(0), Some(100_000), 10);
        assert_eq!(limit.leg, 0);
        assert!(limit.rejection_reason().unwrap().contains("max_new_tokens"));
    }

    #[test]
    fn an_unconfirmed_peer_capacity_is_not_replaced_by_local_fallback() {
        let limit = OutputTokenLimit {
            requested: 32_000,
            effective: 0,
            deployment: None,
            context_available: None,
            leg: 0,
            capacity_pending: true,
        };
        assert!(limit.capacity_pending());
        assert!(limit
            .rejection_reason()
            .unwrap()
            .contains("all the peers of the planned pipeline"));
    }

    #[tokio::test]
    async fn a_live_peer_without_capacity_blocks_model_specific_requests() {
        let mut peer = crate::gateway::testkit::peer("n1", "n1", 8080);
        peer.model = "qwen".into();
        peer.inference_port = Some(8181);
        peer.end_layer = 31;
        peer.total_layers = 32;
        peer.runtime_capacity = None;
        let state = crate::gateway::testkit::state_with("self", vec![peer]).await;

        let limit = state
            .request_output_limit_for_model(Some("qwen"), 32_000, "oi")
            .await;

        assert!(limit.capacity_pending());
        assert_eq!(limit.effective, 0);
        assert!(limit
            .rejection_reason()
            .unwrap()
            .contains("planned pipeline"));
    }

    #[tokio::test]
    async fn capacity_gate_ignores_an_unplanned_peer_without_capacity() {
        let mut ready = crate::gateway::testkit::peer("a-ready", "ready", 8080);
        ready.model = "qwen".into();
        ready.inference_port = Some(8182);
        ready.start_layer = 0;
        ready.end_layer = 31;
        ready.total_layers = 32;
        ready.runtime_capacity = Some(RuntimeCapacity {
            n_ctx: 8_192,
            max_new_tokens: 256,
        });

        let mut alternative = crate::gateway::testkit::peer("z-alternative", "alternative", 8081);
        alternative.model = "qwen".into();
        alternative.inference_port = Some(8183);
        alternative.start_layer = 0;
        alternative.end_layer = 31;
        alternative.total_layers = 32;
        alternative.runtime_capacity = None;

        let state = crate::gateway::testkit::state_with("self", vec![ready, alternative]).await;
        let (_, pending) = state.runtime_capacity_for_model(Some("qwen"), None).await;

        assert!(
            !pending,
            "a route not selected by the planner cannot block the request"
        );
    }

    /// Two machines serve the whole model and one is still loading: the route
    /// is the ready one, and a request is not held until the other finishes -
    /// unless it chose the loading machine as its head.
    #[tokio::test]
    async fn a_replica_still_loading_does_not_hold_the_ready_one() {
        let replica = |id: &str, port: u16, ready: bool| {
            let mut peer = crate::gateway::testkit::peer(id, id, port);
            peer.model = "qwen".into();
            peer.inference_port = Some(port + 100);
            peer.start_layer = 0;
            peer.end_layer = 31;
            peer.total_layers = 32;
            peer.runtime_capacity = ready.then_some(RuntimeCapacity {
                n_ctx: 8_192,
                max_new_tokens: 256,
            });
            peer
        };
        // the loading one sorts first, so it would win every tie
        let loading = replica("a-loading", 8080, false);
        let ready = replica("z-ready", 8081, true);
        let loading_id = loading.node_id.clone();
        let ready_id = ready.node_id.clone();
        let state = crate::gateway::testkit::state_with("self", vec![loading, ready]).await;

        let peers = state.all_peers().await;
        let planned = state
            .planned_peers_for_model(&peers, "qwen", None)
            .await
            .unwrap();
        assert_eq!(planned.len(), 1);
        assert_eq!(
            planned[0].node_id, ready_id,
            "the ready replica is the route"
        );
        let (capacity, pending) = state.runtime_capacity_for_model(Some("qwen"), None).await;
        assert!(!pending && capacity.is_some());
        let chose_ready = state
            .request_output_limit_for_head(Some("qwen"), Some(&ready_id), 32, "oi")
            .await;
        assert!(!chose_ready.capacity_pending());
        // a request that named the loading machine still waits for it
        let (_, pending) = state
            .runtime_capacity_for_model(Some("qwen"), Some(&loading_id))
            .await;
        assert!(
            pending
                || state
                    .planned_peers_for_model(&peers, "qwen", Some(&loading_id))
                    .await
                    .is_none()
        );
    }

    #[tokio::test]
    async fn capacity_gate_does_not_block_an_idle_peer_selected_by_the_pipeline() {
        let mut head = crate::gateway::testkit::peer("head", "head", 8080);
        head.model = "qwen".into();
        head.inference_port = Some(8184);
        head.start_layer = 0;
        head.end_layer = 15;
        head.total_layers = 32;
        head.runtime_capacity = Some(RuntimeCapacity {
            n_ctx: 8_192,
            max_new_tokens: 256,
        });

        let mut tail = crate::gateway::testkit::peer("tail", "tail", 8081);
        tail.model = "qwen".into();
        tail.inference_port = Some(8185);
        tail.start_layer = 16;
        tail.end_layer = 31;
        tail.total_layers = 32;
        tail.idle = true;
        tail.runtime_capacity = None;

        let state = crate::gateway::testkit::state_with("self", vec![head, tail]).await;
        let (_, pending) = state.runtime_capacity_for_model(Some("qwen"), None).await;

        assert!(
            !pending,
            "idle planned peers are woken by generation before inference"
        );
    }

    /// The loop has to stay within the total budget even when the leg does not
    /// divide the total, and the leg can never be zero (division by zero in
    /// `note_leg_boundary`).
    #[test]
    fn the_budget_normalizes_to_usable_numbers() {
        assert_eq!(
            OutputBudget { total: 0, leg: 0 }.normalized(),
            OutputBudget { total: 1, leg: 1 }
        );
        assert_eq!(
            OutputBudget {
                total: 10,
                leg: 1_000
            }
            .normalized(),
            OutputBudget { total: 10, leg: 10 }
        );
        assert_eq!(
            OutputBudget::single(7).normalized(),
            OutputBudget { total: 7, leg: 7 }
        );
    }

    /// The leg count is what makes the seam inspectable. It advances
    /// when a leg closes, and does **not** advance on the last one - `legs` is how many
    /// legs the response used, not how many would fit.
    #[test]
    fn legs_are_counted_as_the_loop_crosses_each_deployment_budget() {
        let budget = OutputBudget { total: 10, leg: 4 };
        let mut legs = 1;
        let mut observed = Vec::new();
        for tokens in 1..=10u32 {
            note_leg_boundary(budget, tokens, &mut legs);
            observed.push(legs);
        }
        assert_eq!(observed, vec![1, 1, 1, 2, 2, 2, 2, 3, 3, 3]);
        assert_eq!(legs, 3);
    }

    #[test]
    fn a_generation_that_fits_one_leg_reports_a_single_leg() {
        let budget = OutputBudget {
            total: 100,
            leg: 100,
        };
        let mut legs = 1;
        for tokens in 1..=100u32 {
            note_leg_boundary(budget, tokens, &mut legs);
        }
        assert_eq!(legs, 1, "finishing the total opens no leg");
    }

    fn cfg(n_ctx: u32, n_batch: u32, max_new: u32, max_sessions: u32) -> NodeConfig {
        NodeConfig {
            deploy_id: String::new(),
            model_path: String::new(),
            mmproj_path: None,
            mtp_draft_path: None,
            model_label: String::new(),
            deployment_name: String::new(),
            start_layer: 0,
            end_layer: 0,
            total_layers: 0,
            peer_count: 1,
            peer_index: 0,
            primary: true,
            inference_service: None,
            engine_settings: Default::default(),
            inference_role: Default::default(),
            prefill_min_tokens: None,
            inference_port: 8181,
            n_gpu_layers: 99,
            gpus: None,
            n_ctx,
            offload_kqv: true,
            hidden_state_dtype: crate::wire::WireDtype::F16,
            cache_type_k: crate::config::KvCacheType::F16,
            cache_type_v: crate::config::KvCacheType::F16,
            slot_save_path: None,
            cache_ram_mib: None,
            fit_memory: true,
            fit_memory_margin_mb: crate::runtime::DEFAULT_FIT_MEMORY_MARGIN_MB,
            n_batch,
            n_ubatch: llama_engine::DEFAULT_N_UBATCH,
            max_sessions,
            batching_enabled: true,
            max_queue_requests: 128,
            batch_window_ms: 4,
            max_batch_sequences: u32::MAX,
            max_batch_tokens: u32::MAX,
            prefill_chunk_tokens: crate::prefill::DEFAULT_CHUNK_TOKENS,
            prefill_max_inflight_chunks:
                crate::prefill::PrefillOverlapWindow::DEFAULT_MAX_INFLIGHT_CHUNKS as u32,
            max_new_tokens: max_new,
            temperature: 0.7,
            top_p: 0.9,
            top_k: 40,
            repeat_penalty: 1.15,
            repeat_last_n: 64,
            presence_penalty: 0.0,
            frequency_penalty: 0.0,
            min_p: 0.0,
            seed: llama_engine::llm::DEFAULT_SAMPLER_SEED,
            dry_multiplier: 0.0,
            dry_base: 1.75,
            dry_allowed_length: 2,
            dry_penalty_last_n: 1024,
            reasoning_budget: -1,
            chat_template: None,
            no_thinking: true,
            single_peer: false,
            no_embeddings: false,
            speculative_decoding_enabled: false,
            mtp_enabled: false,
            mtp_draft_tokens: 3,
            mtp_min_probability: 0.0,
            mtp_cpu_fallback_enabled: true,
            mtp_placement: Default::default(),
            moe_experts_in_ram: false,
            moe_cache_mib: 0,
            adaptive_prefill_chunks: true,
            unload_if_idle: false,
            yield_gpu_to_images: false,
            yield_gpu_to_jupyter: false,
            idle_minutes: 60,
            tp: None,
            speculative_k: 4,
            speculative_lookup_window: 3,
        }
    }

    /// The whole point of the fix: one session means the configured context is
    /// the window, instead of an eighth of it.
    #[test]
    fn a_single_session_gets_the_whole_context() {
        let c = cfg(262_144, 262_144, 1024, 1);
        assert_eq!(prompt_budget(&c), 262_144 - 1024);
    }

    #[test]
    fn each_session_keeps_the_configured_window() {
        let c = cfg(262_144, 262_144, 1024, 8);
        assert_eq!(prompt_budget(&c), 262_144 - 1024);
    }

    /// The bug a harness hits on its first real conversation: with the prompt
    /// travelling in chunks, a small `n_batch` must not cap the prompt. The Pi
    /// sent ~23k tokens into a 32k window and was refused against a limit of
    /// 512, which was `n_batch`.
    #[test]
    fn n_batch_no_longer_caps_the_prompt() {
        let c = cfg(32_768, 512, 1024, 1);
        assert_eq!(prompt_budget(&c), 32_768 - 1024);
    }

    /// `n_batch` did not stop mattering — it moved to the chunk, which is what
    /// llama.cpp actually decodes in one go.
    #[test]
    fn n_batch_caps_the_chunk_instead() {
        let c = cfg(32_768, 512, 1024, 1);
        assert_eq!(prompt_chunk_tokens(&c), 512);

        let wide = cfg(32_768, 4096, 1024, 1);
        assert_eq!(
            prompt_chunk_tokens(&wide),
            crate::prefill::DEFAULT_CHUNK_TOKENS
        );
    }

    #[test]
    fn zero_sessions_does_not_divide_by_zero() {
        let c = cfg(8192, 8192, 256, 0);
        assert_eq!(prompt_budget(&c), 8192 - 256);
    }
}

#[cfg(test)]
mod remote_stream_selection_tests {
    use super::*;

    fn mtp_capabilities() -> Vec<String> {
        vec![
            crate::pipeline::CAP_SPECULATE_LOOKUP.into(),
            crate::pipeline::CAP_SPECULATE_MTP_SLICED.into(),
            crate::pipeline::CAP_SPECULATE_MTP.into(),
        ]
    }

    fn plan(node_id: &str, capabilities: Vec<String>) -> PipelinePlan {
        PipelinePlan {
            steps: vec![crate::pipeline::PipelineStep {
                node_id: node_id.into(),
                inference_url: "http://127.0.0.1:8181".into(),
                inference_candidates: Vec::new(),
                quic_addr_candidates: Vec::new(),
                start_layer: 0,
                end_layer: 31,
                exec_start: 0,
                exec_end: 31,
                inference_frame_capabilities: capabilities,
                endpoint_id: None,
                endpoint_addr_candidates: Vec::new(),
                pubkey: Default::default(),
                route: None,
                route_remaining: 0,
            }],
            edges: Vec::new(),
        }
    }

    #[test]
    fn remote_stream_never_replaces_the_local_shortcut() {
        let plan = plan(
            "local",
            vec![crate::pipeline::CAP_REMOTE_TOKEN_STREAM.into()],
        );
        assert!(!remote_stream_capable(&plan, "local", true));
    }

    #[test]
    fn remote_stream_requires_the_new_capability_and_a_callback() {
        let without_cap = plan("remote", Vec::new());
        assert!(!remote_stream_capable(&without_cap, "local", true));
        let with_cap = plan(
            "remote",
            vec![crate::pipeline::CAP_REMOTE_TOKEN_STREAM.into()],
        );
        assert!(remote_stream_capable(&with_cap, "local", true));
        assert!(!remote_stream_capable(&with_cap, "local", false));
    }

    #[test]
    fn remote_stream_keeps_the_remaining_pipeline_inside_the_remote_head() {
        let mut multi = plan(
            "remote-head",
            vec![crate::pipeline::CAP_REMOTE_TOKEN_STREAM.into()],
        );
        multi.steps.push(crate::pipeline::PipelineStep {
            node_id: "remote-tail".into(),
            inference_url: "http://127.0.0.1:8182".into(),
            inference_candidates: Vec::new(),
            quic_addr_candidates: Vec::new(),
            start_layer: 32,
            end_layer: 63,
            exec_start: 32,
            exec_end: 63,
            inference_frame_capabilities: Vec::new(),
            endpoint_id: None,
            endpoint_addr_candidates: Vec::new(),
            pubkey: Default::default(),
            route: None,
            route_remaining: 0,
        });
        assert!(remote_stream_capable(&multi, "local", true));
    }

    #[test]
    fn a_two_hop_remote_stream_turns_off_synchronous_mtp_per_cycle() {
        let mut multi = plan(
            "remote-head",
            [
                vec![crate::pipeline::CAP_REMOTE_TOKEN_STREAM.into()],
                mtp_capabilities(),
            ]
            .concat(),
        );
        multi.steps[0]
            .inference_frame_capabilities
            .extend(mtp_capabilities());
        multi.steps.push(crate::pipeline::PipelineStep {
            node_id: "remote-tail".into(),
            inference_url: "http://127.0.0.1:8182".into(),
            inference_candidates: Vec::new(),
            quic_addr_candidates: Vec::new(),
            start_layer: 32,
            end_layer: 63,
            exec_start: 32,
            exec_end: 63,
            inference_frame_capabilities: mtp_capabilities(),
            endpoint_id: None,
            endpoint_addr_candidates: Vec::new(),
            pubkey: Default::default(),
            route: None,
            route_remaining: 0,
        });

        let speculate = remote_stream_speculation(
            &multi,
            true,
            false,
            4,
            3,
            4,
            crate::prefill::DraftSource::Lookup,
        );
        assert!(speculate.is_none());
    }

    #[test]
    fn a_sliced_remote_stream_asks_for_mtp_when_the_plan_supports_it() {
        let sliced = remote_stream_speculation(
            &multi_plan_with_mtp(),
            true,
            true,
            4,
            3,
            4,
            crate::prefill::DraftSource::Mtp,
        )
        .expect("a sliced plan with MTP must ask for MTP in the remote stream");
        assert_eq!(sliced.source, crate::infer_server::DraftSource::Mtp);
        assert_eq!(sliced.k, 4);
    }

    fn multi_plan_with_mtp() -> PipelinePlan {
        let mut multi = plan(
            "remote-head",
            [
                vec![crate::pipeline::CAP_REMOTE_TOKEN_STREAM.into()],
                mtp_capabilities(),
            ]
            .concat(),
        );
        multi.steps[0]
            .inference_frame_capabilities
            .extend(mtp_capabilities());
        multi.steps.push(crate::pipeline::PipelineStep {
            node_id: "remote-tail".into(),
            inference_url: "http://127.0.0.1:8182".into(),
            inference_candidates: Vec::new(),
            quic_addr_candidates: Vec::new(),
            start_layer: 32,
            end_layer: 63,
            exec_start: 32,
            exec_end: 63,
            inference_frame_capabilities: mtp_capabilities(),
            endpoint_id: None,
            endpoint_addr_candidates: Vec::new(),
            pubkey: Default::default(),
            route: None,
            route_remaining: 0,
        });
        multi
    }

    #[test]
    fn a_one_hop_remote_stream_preserves_the_whole_model_mtp() {
        let single = plan("remote-head", mtp_capabilities());
        let speculate = remote_stream_speculation(
            &single,
            true,
            true,
            4,
            3,
            4,
            crate::prefill::DraftSource::Mtp,
        )
        .expect("whole model MTP does not depend on a sliced draft");
        assert_eq!(speculate.source, crate::infer_server::DraftSource::Mtp);
    }

    #[test]
    fn a_gateway_without_a_local_runtime_uses_the_remote_mtp_capability() {
        assert!(mtp_enabled_for_plan(None, true));
        assert!(!mtp_enabled_for_plan(None, false));
        assert!(!mtp_enabled_for_plan(Some(false), true));
    }

    #[test]
    fn a_two_hop_stream_does_not_turn_off_mtp_after_the_warmup_token() {
        let step = crate::prefill::SpeculativeStep {
            accepted: vec![(4, "A".into())],
            done: false,
            accept_count: 1,
            batch_width: 1,
            speculated: false,
            speculation_active: true,
            speculation_disabled_reason: None,
            speculation_disabled_detail: None,
            next_draft: Some(vec![5, 6]),
            trace: crate::prefill::RequestTrace::new("qwen", &[("remote-head", 0, 31)]),
        };

        assert!(sliced_mtp_round_continues(true, false, &step));
    }

    #[test]
    fn a_remote_stream_asks_for_no_extra_rollback_per_batch() {
        assert!(!gateway_rollback_needed(true, 1, 4));
        assert!(gateway_rollback_needed(false, 1, 4));
        assert!(!gateway_rollback_needed(true, 4, 4));
    }

    #[test]
    fn a_peer_without_sliced_mtp_capability_degrades_with_a_reason() {
        let mut multi = plan(
            "remote-head",
            vec![crate::pipeline::CAP_REMOTE_TOKEN_STREAM.into()],
        );
        multi.steps.push(crate::pipeline::PipelineStep {
            node_id: "remote-tail".into(),
            inference_url: "http://127.0.0.1:8182".into(),
            inference_candidates: Vec::new(),
            quic_addr_candidates: Vec::new(),
            start_layer: 32,
            end_layer: 63,
            exec_start: 32,
            exec_end: 63,
            inference_frame_capabilities: Vec::new(),
            endpoint_id: None,
            endpoint_addr_candidates: Vec::new(),
            pubkey: Default::default(),
            route: None,
            route_remaining: 0,
        });

        assert_eq!(
            sliced_mtp_disable_reason(&multi),
            crate::infer_server::SPECULATION_REASON_PEER_WITHOUT_SLICED_MTP_WIRE
        );
        assert!(remote_stream_speculation(
            &multi,
            true,
            true,
            4,
            3,
            4,
            crate::prefill::DraftSource::Mtp,
        )
        .is_none());
    }
}

#[cfg(test)]
mod peer_visibility_tests {
    use super::*;

    fn peer(id: &str) -> PeerInfo {
        PeerInfo {
            deploy_id: String::new(),
            deployment_name: String::new(),
            tls: false,
            node_id: id.into(),
            pubkey: String::new(),
            net_id: None,
            trust_version: None,
            pom_version: String::new(),
            pom_build: String::new(),
            protocol: crate::network::NETWORK_PROTOCOL,
            relay: None,
            anon_tunnel: None,
            addr: "127.0.0.1:42777".into(),
            addr_candidates: Vec::new(),
            model: "qwen35".into(),
            start_layer: 0,
            end_layer: 15,
            total_layers: 32,
            memory_mb: 0.0,
            last_seen: chrono::Utc::now(),
            inference_port: Some(8181),
            inference_quic_port: None,
            inference_frame_capabilities: Vec::new(),
            gateway_port: Some(8090),
            gateway_quic_port: None,
            profile: crate::profile::NodeProfile::Worker,
            hostname: String::new(),
            capabilities: Vec::new(),
            connection_verified: false,
            disk_total_mb: 0,
            disk_free_mb: 0,
            api_keys_active: 0,
            endpoint_id: None,
            endpoint_addrs: Vec::new(),
            tp: None,
            runtime_capacity: None,
            idle: false,
            lent: false,
            direct_only: false,
            instance: None,
        }
    }

    #[test]
    fn a_blocked_peer_is_excluded_from_cluster_planning() {
        let visible =
            peers_visible_to_cluster(vec![peer("current"), peer("stale")], &["stale".to_string()]);

        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].node_id, "current");
    }

    #[tokio::test]
    async fn a_peer_whose_inference_health_times_out_is_excluded_from_the_plan() {
        let healthy_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let healthy_port = healthy_listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let app = axum::Router::new().route(
                "/health",
                axum::routing::get(|| async {
                    axum::Json(serde_json::json!({
                        "status": "ok",
                        "model_loaded": true,
                    }))
                }),
            );
            axum::serve(healthy_listener, app).await.unwrap();
        });

        let stalled_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let stalled_port = stalled_listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let _connection = stalled_listener.accept().await.unwrap();
            std::future::pending::<()>().await;
        });

        let mut healthy = peer("healthy");
        healthy.inference_port = Some(healthy_port);
        let mut stalled = peer("stalled");
        stalled.inference_port = Some(stalled_port);

        let health = std::sync::Arc::new(super::AdmissionHealth::default());
        let clients = crate::peer_client::PeerClients::new(std::time::Duration::from_secs(600));
        let state = crate::gateway::testkit::state_with("eu", vec![]).await;
        let reachable = ready_for_pipeline(
            &clients,
            &health,
            &state.network,
            vec![healthy.clone(), stalled.clone()],
            Duration::from_millis(25),
        )
        .await;

        assert_eq!(reachable.len(), 1);
        assert_eq!(reachable[0].node_id, "healthy");

        // The defense has to stay up on the next request: the peer that
        // failed stays out, now without even costing the probe.
        let start = std::time::Instant::now();
        let reachable = ready_for_pipeline(
            &clients,
            &health,
            &state.network,
            vec![healthy, stalled],
            Duration::from_millis(25),
        )
        .await;
        let in_quarantine = start.elapsed();

        assert_eq!(reachable.len(), 1);
        assert_eq!(reachable[0].node_id, "healthy");
        assert!(
            in_quarantine < Duration::from_millis(25),
            "peer in quarantine was probed again: {in_quarantine:?}"
        );
    }

    /// A peer whose first announced address does not answer - the IPv6 that
    /// nobody reaches, in the real case - enters the plan through the next address,
    /// and that address is remembered as the one that answered.
    #[tokio::test]
    async fn the_admission_probe_tries_every_inference_address() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let app = axum::Router::new().route(
                "/health",
                axum::routing::get(|| async {
                    axum::Json(serde_json::json!({ "status": "ok", "model_loaded": true }))
                }),
            );
            axum::serve(listener, app).await.unwrap();
        });

        let mut head = peer("head");
        head.addr = "127.0.0.2:42777".into();
        head.addr_candidates = vec!["127.0.0.2:42777".into(), "127.0.0.1:42777".into()];
        head.inference_port = Some(port);

        let health = std::sync::Arc::new(super::AdmissionHealth::default());
        let clients = crate::peer_client::PeerClients::new(std::time::Duration::from_secs(600));
        let state = crate::gateway::testkit::state_with("eu", vec![]).await;
        let reachable = ready_for_pipeline(
            &clients,
            &health,
            &state.network,
            vec![head],
            Duration::from_millis(500),
        )
        .await;

        assert_eq!(reachable.len(), 1);
        assert!(state
            .network
            .routes
            .last_success("head")
            .is_some_and(|url| url.contains("127.0.0.1")));
    }

    /// The first prompt after a boot or a join: the peer was never admitted, and its cold
    /// `/health` takes longer than `ADMISSION_BUDGET`. It must still enter the plan, which
    /// waits up to `FIRST_ADMISSION_BUDGET` for it. Once remembered, the next request is back
    /// to the short budget and plans with the memory while the probe finishes.
    #[tokio::test]
    async fn a_peer_never_admitted_gets_the_longer_first_wait() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let app = axum::Router::new().route(
                "/health",
                axum::routing::get(|| async {
                    tokio::time::sleep(Duration::from_millis(600)).await;
                    axum::Json(serde_json::json!({ "status": "ok", "model_loaded": true }))
                }),
            );
            axum::serve(listener, app).await.unwrap();
        });

        let mut cold = peer("cold");
        cold.inference_port = Some(port);

        let health = std::sync::Arc::new(super::AdmissionHealth::default());
        let clients = crate::peer_client::PeerClients::new(std::time::Duration::from_secs(600));
        let state = crate::gateway::testkit::state_with("eu", vec![]).await;
        let first = ready_for_pipeline(
            &clients,
            &health,
            &state.network,
            vec![cold.clone()],
            Duration::from_secs(2),
        )
        .await;
        assert_eq!(first.len(), 1, "a cold first probe left the peer out");

        let start = std::time::Instant::now();
        let second = ready_for_pipeline(
            &clients,
            &health,
            &state.network,
            vec![cold],
            Duration::from_secs(2),
        )
        .await;
        let waited = start.elapsed();
        assert_eq!(second.len(), 1);
        assert!(
            waited < Duration::from_millis(500),
            "a remembered peer waited past the short budget: {waited:?}"
        );
    }

    /// A control call to this node itself goes to loopback, never to its
    /// announced addresses: on a Mac without the Local Network permission the
    /// machine cannot reach its own LAN IP, and the deployment survey left it
    /// off its own deployment screen.
    #[tokio::test]
    async fn a_control_call_to_this_node_goes_to_loopback() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let app = axum::Router::new().route(
                "/api/ui/node",
                axum::routing::get(|| async { axum::Json(serde_json::json!({ "ok": true })) }),
            );
            axum::serve(listener, app).await.unwrap();
        });
        let mut state = crate::gateway::testkit::state_with("me", vec![]).await;
        state.network = std::sync::Arc::new(
            crate::network::Network::testkit("me".into(), "pk".into(), vec![], None, Some(port))
                .await
                .unwrap(),
        );
        // Announced only on an address nobody answers (TEST-NET-3).
        let mut me = peer("me");
        me.addr = "203.0.113.7:9".into();
        me.addr_candidates = vec!["203.0.113.7:9".into()];
        me.gateway_port = Some(9);

        let response = state
            .control_get(&me, "/api/ui/node", Duration::from_secs(2))
            .await
            .expect("the call to itself reached loopback");
        assert!(response.status().is_success());
    }

    /// The gateway's own entry is read on loopback, never through its public
    /// addresses: on a head busy with a long prompt that dial missed the budget
    /// and its layers fell out of the plan ("Gap at layer 0").
    #[tokio::test]
    async fn the_gateway_admits_itself_on_loopback() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let app = axum::Router::new().route(
                "/health",
                axum::routing::get(|| async {
                    axum::Json(serde_json::json!({
                        "status": "ok",
                        "model_loaded": true,
                        "start_layer": 0,
                        "end_layer": 15,
                        "total_layers": 41,
                    }))
                }),
            );
            axum::serve(listener, app).await.unwrap();
        });
        let network = std::sync::Arc::new(
            crate::network::Network::testkit("me".into(), "pk".into(), vec![], Some(port), None)
                .await
                .unwrap(),
        );
        // No dialable address at all: only the loopback can admit it.
        let mut me = peer("me");
        me.inference_port = Some(port);
        me.addr = String::new();
        me.addr_candidates.clear();

        let health = std::sync::Arc::new(super::AdmissionHealth::default());
        let clients = crate::peer_client::PeerClients::new(std::time::Duration::from_secs(600));
        let admitted = ready_for_pipeline(
            &clients,
            &health,
            &network,
            vec![me],
            Duration::from_secs(2),
        )
        .await;
        assert_eq!(admitted.len(), 1, "the gateway left itself out");
        assert_eq!((admitted[0].start_layer, admitted[0].end_layer), (0, 15));
    }

    /// A probe that misses the budget falls back to the remembered admission,
    /// which can be minutes old. Its liveness must come from the announcement
    /// this request holds, or the planner drops it as dead and reports a gap
    /// at its layers ("Gap at layer 0").
    #[tokio::test]
    async fn a_remembered_admission_takes_the_liveness_of_the_current_announcement() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let app = axum::Router::new().route(
                "/health",
                axum::routing::get(|| async {
                    tokio::time::sleep(Duration::from_millis(600)).await;
                    axum::Json(serde_json::json!({ "status": "ok", "model_loaded": true }))
                }),
            );
            axum::serve(listener, app).await.unwrap();
        });

        let mut head = peer("head");
        head.inference_port = Some(port);
        head.last_seen = chrono::Utc::now() - chrono::Duration::seconds(120);

        let health = std::sync::Arc::new(super::AdmissionHealth::default());
        let clients = crate::peer_client::PeerClients::new(std::time::Duration::from_secs(600));
        let state = crate::gateway::testkit::state_with("eu", vec![]).await;
        let first = ready_for_pipeline(
            &clients,
            &health,
            &state.network,
            vec![head.clone()],
            Duration::from_secs(2),
        )
        .await;
        assert_eq!(first.len(), 1);

        head.last_seen = chrono::Utc::now();
        let second = ready_for_pipeline(
            &clients,
            &health,
            &state.network,
            vec![head],
            Duration::from_secs(2),
        )
        .await;
        assert_eq!(second.len(), 1);
        assert!(
            second[0].is_alive(),
            "the remembered admission kept a stale last_seen"
        );
    }

    #[tokio::test]
    async fn a_health_probe_refreshes_stale_layer_coverage_before_planning() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let app = axum::Router::new().route(
                "/health",
                axum::routing::get(|| async {
                    axum::Json(serde_json::json!({
                        "status": "ok",
                        "model_loaded": true,
                        "model_label": "qwen35",
                        "deploy_id": "d-1234abcd",
                        "start_layer": 0,
                        "end_layer": 31,
                        "total_layers": 32,
                    }))
                }),
            );
            axum::serve(listener, app).await.unwrap();
        });

        // The network announcement still carries the old one-layer slice, as
        // can happen between apply and the next authenticated announce. The
        // inference server already knows the complete current assignment.
        let mut stale = peer("qwen-head");
        stale.model = "old-model".into();
        stale.deploy_id = "d-old0000".into();
        stale.start_layer = 0;
        stale.end_layer = 0;
        stale.total_layers = 32;
        stale.inference_port = Some(port);

        let health = std::sync::Arc::new(super::AdmissionHealth::default());
        let clients = crate::peer_client::PeerClients::new(std::time::Duration::from_secs(600));
        let state = crate::gateway::testkit::state_with("eu", vec![]).await;
        let reachable = ready_for_pipeline(
            &clients,
            &health,
            &state.network,
            vec![stale],
            Duration::from_millis(100),
        )
        .await;

        let peers = reachable;
        assert_eq!(peers[0].end_layer, 31);
        let plan = crate::pipeline::plan_pipeline(
            &peers,
            "qwen35",
            Some("d-1234abcd"),
            32,
            &crate::pipeline::LoadTracker::new(),
        )
        .await;
        assert!(plan.is_some(), "the coverage confirmed by health must plan");
    }

    #[tokio::test]
    async fn local_peer_preserves_the_active_deployment_selector() {
        let state = crate::gateway::testkit::state_with("self", vec![]).await;
        *state.local_assignment.write().await = Some(LayerAssignment {
            deploy_id: "deployment-42".into(),
            deployment_name: String::new(),
            model: "qwen".into(),
            total_layers: 32,
            start_layer: 0,
            end_layer: 15,
            layers_count: 16,
            memory_used_mb: 0.0,
            memory_allocated_mb: 0.0,
        });

        let peers = state.all_peers().await;
        let local = peers
            .iter()
            .find(|peer| peer.node_id == "self")
            .expect("the gateway always includes the local peer");
        assert_eq!(local.deploy_id, "deployment-42");
    }
}

#[cfg(test)]
mod replicated_admin_logs_tests {
    use super::*;
    use crate::gateway::testkit::body_of;
    use tower::ServiceExt;

    #[tokio::test]
    async fn secondary_lists_local_replicas_without_the_principal() {
        let state = testkit::secondary_admin_state("secondary").await;
        assert!(state.network.peers.read().await.is_empty());

        assert!(state.cluster_logs.try_ingest_remote(
            "worker",
            crate::cluster_logs::LogBatch {
                source_node_id: "worker".into(),
                entries: vec![crate::cluster_logs::LogEntry {
                    node_id: "worker".into(),
                    node_name: "worker-1".into(),
                    deploy_id: "deploy-1".into(),
                    origin_at: "2026-09-11T12:00:00Z".into(),
                    level: "INFO".into(),
                    target: "worker::test".into(),
                    message: "processo iniciou".into(),
                }],
                dropped: 0,
            }
        ));

        let request = crate::reqlog::AuditRequest {
            id: "request-1".into(),
            received_at: "2026-09-11T12:00:00Z".into(),
            route: "/v1/chat/completions".into(),
            model: "model".into(),
            caller: crate::reqlog::Caller::operator(),
            entry_node_id: "worker".into(),
            prompt: "hello".into(),
            request_details: serde_json::json!({"stream": false}),
        };
        let completion = crate::reqlog::AuditCompletion {
            completed_at: "2026-09-11T12:00:01Z".into(),
            result: Some("world".into()),
            telemetry: None,
            timings: None,
            source: "distributed".into(),
            hops: vec!["worker".into()],
            prompt_tokens: Some(1),
            completion_tokens: Some(1),
            duration_ms: Some(1000),
            status: crate::reqlog::AuditStatus::Ok,
            error: None,
        };
        assert!(state.audit.try_ingest_remote(
            "worker",
            crate::reqlog::AuditEvent::Complete {
                id: request.id.clone(),
                completion,
            }
        ));
        assert!(state
            .audit
            .try_ingest_remote("worker", crate::reqlog::AuditEvent::Begin(request)));

        state.audit.flush();
        // The secondary accepts the process log, and keeping it is the logs
        // plugin's: without the plugin there is nothing to read back.
        let logs = state
            .cluster_logs
            .list(Some("deploy-1"), Some(10))
            .await
            .expect("local logs");
        let requests = state
            .audit
            .list(crate::reqlog::AuditQuery::default())
            .await
            .expect("auditoria local");

        assert!(logs.is_none());
        assert_eq!(requests.entries.len(), 1);
        assert_eq!(requests.entries[0].id, "request-1");
        assert_eq!(requests.entries[0].status, "ok");
    }

    #[tokio::test]
    async fn secondary_admin_can_open_both_log_surfaces() {
        let state = testkit::secondary_admin_state("secondary").await;
        let app = Router::new()
            .merge(crate::webui::routes())
            .with_state(state.clone())
            .layer(middleware::from_fn_with_state(
                state,
                require_admin_for_surface,
            ));
        // Both pass the admin surface; without the logs plugin each one
        // answers its own refusal, not the surface's.
        for (path, expected) in [
            ("/api/ui/cluster-logs", StatusCode::FORBIDDEN),
            ("/api/ui/requests", StatusCode::FORBIDDEN),
        ] {
            let mut request = Request::get(path)
                .header("authorization", "Bearer chave")
                .body(axum::body::Body::empty())
                .expect("test request");
            request
                .extensions_mut()
                .insert(crate::serve::PeerAddr("127.0.0.1:1234".parse().unwrap()));
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), expected, "rota={path}");
        }
    }

    #[tokio::test]
    async fn plugin_status_requires_admin_and_defaults_to_inactive() {
        let mut state = testkit::state_with("enterprise-free", vec![]).await;
        state
            .database
            .save_local_setting("plugin_license:logs", &serde_json::json!({}))
            .expect("register an inactive runtime for the test");
        state.plugins = crate::plugins::PluginManager::runtime_with_database(
            "enterprise-free",
            state.database.clone(),
        );
        let app = Router::new()
            .merge(crate::webui::routes())
            .with_state(state);

        let anonymous_status = app
            .clone()
            .oneshot(
                Request::get("/api/ui/plugins")
                    .body(axum::body::Body::empty())
                    .expect("anonymous status request"),
            )
            .await
            .expect("anonymous status response");
        assert_eq!(anonymous_status.status(), StatusCode::UNAUTHORIZED);

        let status = app
            .clone()
            .oneshot(
                Request::get("/api/ui/plugins")
                    .header("authorization", "Bearer chave")
                    .body(axum::body::Body::empty())
                    .expect("status request"),
            )
            .await
            .expect("status response");
        assert_eq!(status.status(), StatusCode::OK);
        let plugins: serde_json::Value = body_of(status).await;
        let logs = plugins
            .as_array()
            .expect("plugin list")
            .iter()
            .find(|plugin| plugin["code"] == "logs")
            .expect("logs plugin entry");
        assert_eq!(logs["active"], false);
        assert_eq!(logs["state"], "needs_activation");
        assert_eq!(logs["manage_url"], "https://pieceofmind.cloud/plugins/");

        let check = app
            .clone()
            .oneshot(
                Request::post("/api/ui/pom-update/check")
                    .header("authorization", "Bearer chave")
                    .body(axum::body::Body::empty())
                    .expect("check request"),
            )
            .await
            .expect("check response");
        assert_eq!(check.status(), StatusCode::OK);
        let check: serde_json::Value = body_of(check).await;
        assert_eq!(check["core_update"], serde_json::Value::Null);

        let request_logs = app
            .clone()
            .oneshot(
                Request::get("/api/ui/requests")
                    .header("authorization", "Bearer chave")
                    .body(axum::body::Body::empty())
                    .expect("logs request"),
            )
            .await
            .expect("logs response");
        assert_eq!(request_logs.status(), StatusCode::FORBIDDEN);
        let error: serde_json::Value = body_of(request_logs).await;
        assert_eq!(error["code"], "enterprise_required");

        let statistics = app
            .oneshot(
                Request::get("/api/ui/requests/stats")
                    .header("authorization", "Bearer chave")
                    .body(axum::body::Body::empty())
                    .expect("statistics request"),
            )
            .await
            .expect("statistics response");
        assert_eq!(statistics.status(), StatusCode::FORBIDDEN);
        let error: serde_json::Value = body_of(statistics).await;
        assert_eq!(error["code"], "enterprise_required");
        assert_eq!(error["manage_url"], "https://pieceofmind.cloud/plugins/");
    }

    /// A node on its own local network hears no announce: the networks it
    /// lists come from the relays. The locate route has to answer for them,
    /// and still refuse a key the node never listed.
    #[tokio::test]
    async fn a_network_listed_by_a_relay_can_be_located() {
        let state = testkit::state_with("local-node", vec![]).await;
        let listed_key = pkarr::Keypair::random().to_uri_string();
        let stranger_key = pkarr::Keypair::random().to_uri_string();
        let locate = |key: String| {
            super::locate_public_network(State(state.clone()), Query(super::LocateQuery { key }))
        };

        let response = locate(listed_key.clone()).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);

        let mut view: PublicNetworkView = serde_json::from_value(serde_json::json!({
            "cluster_id": "remote",
            "name": "Rede remota",
            "fingerprint": "fp-remote",
            "card": crate::network_authority::test_card_json(),
            "organization": "",
            "description": "",
            "rules": "",
            "channels": "",
            "country_code": "BR",
            "country_name": "Brasil",
            "city": "Curitiba",
            "geo_label": "br.curitiba",
            "admission": "automatic",
            "location": null,
            "discovered_via": "node",
        }))
        .unwrap();
        view.publisher_key = listed_key.clone();
        super::remember_listed_publishers(&[view]);

        // The testkit has no pkarr node, so the answer is "unresolved" - what
        // matters is that the route answered instead of refusing the key.
        let response = locate(listed_key).await;
        assert_eq!(response.status(), StatusCode::OK);
        let answer: serde_json::Value = body_of(response).await;
        assert_eq!(answer["reachability"], "unresolved");

        let response = locate(stranger_key).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn a_listed_network_is_placed_by_its_coordinates_not_by_its_words() {
        let listed = |location: Option<(f64, f64)>| -> super::PublicNetworkView {
            serde_json::from_value(serde_json::json!({
                "cluster_id": "rede",
                "name": "Rede",
                "fingerprint": "f",
                "card": crate::network_authority::test_card_json(),
                "organization": "",
                "description": "",
                "rules": "",
                "channels": "",
                "country_code": "JP",
                "country_name": "Japan",
                "city": "Tokyo",
                "geo_label": "com.jp.tokyo.node",
                "admission": "automatic",
                "location": location.map(|(latitude, longitude)| serde_json::json!({
                    "latitude": latitude,
                    "longitude": longitude,
                })),
                "discovered_via": "pkarr",
            }))
            .unwrap()
        };
        let mut networks = vec![listed(Some((-25.43, -49.27))), listed(None)];
        super::resolve_places(&mut networks);

        // It said Tokyo and pointed at Curitiba: the point is what counts.
        assert_eq!(networks[0].city, "Curitiba");
        assert_eq!(networks[0].state, "Paraná");
        assert_eq!(networks[0].country_code, "BR");
        // Without coordinates there is no place to show, whatever it said.
        assert!(networks[1].city.is_empty() && networks[1].country_code.is_empty());
        assert!(networks[1].country_name.is_empty() && networks[1].state.is_empty());
    }

    #[tokio::test]
    async fn a_listed_network_is_accepted_only_when_it_certifies_itself() {
        let state = testkit::state_with("listing-node", vec![]).await;
        let document = state.admin_trust.document();
        let view = |fingerprint: String, publisher_key: &str| super::PublicNetworkView {
            protocol: crate::network::NETWORK_PROTOCOL,
            cluster_id: document.net().0.clone(),
            name: "Rede listada".into(),
            fingerprint,
            publisher_key: publisher_key.into(),
            relay_hints: Vec::new(),
            card: document.card.clone().unwrap(),
            organization: String::new(),
            description: String::new(),
            rules: String::new(),
            channels: String::new(),
            country_code: "BR".into(),
            country_name: "Brasil".into(),
            state: String::new(),
            city: "Curitiba".into(),
            geo_label: "br.curitiba".into(),
            admission: crate::config::Admission::Automatic,
            accepted_enrollments: Default::default(),
            public_stats: false,
            lobby_chat: false,
            location: None,
            discovered_via: "pkarr".into(),
            directory_replicas: Vec::new(),
        };
        let fingerprint = crate::network_authority::anchor_fingerprint(&document);
        let expected_key =
            crate::pkarr_node::PkarrNode::public_key_uri_from_hex(&document.principal().pubkey)
                .unwrap();

        // The key in the listing is ignored: it comes from the card.
        let accepted =
            super::validated_listed_network(view(fingerprint.clone(), "pk:someone-else")).unwrap();
        assert_eq!(accepted.publisher_key, expected_key);
        assert_eq!(accepted.discovered_via, "node");

        assert!(super::validated_listed_network(view("not-the-fingerprint".into(), "")).is_none());
        // A relay keeps a publication only from the network's own principal.
        let published =
            super::validated_publication(view(fingerprint.clone(), ""), &document.principal().pubkey)
                .unwrap();
        assert_eq!(published.discovered_via, "published");
        assert_eq!(published.publisher_key, expected_key);
        let stranger = crate::identity::Identity::generate().public_key_hex();
        assert!(super::validated_publication(view(fingerprint.clone(), ""), &stranger).is_none());

        let mut broken = view(fingerprint, "");
        broken.card.name = "edited after signing".into();
        assert!(super::validated_listed_network(broken).is_none());
    }

    #[tokio::test]
    async fn private_node_lists_a_federated_record_without_private_p2p_candidates() {
        let state = testkit::state_with("private-node", vec![]).await;
        state.auth.write().await.network.listing = crate::config::NetworkListing::Private;
        let network = crate::public_directory::PublicDirectoryNetwork {
            withdrawn: false,
            protocol: crate::network::NETWORK_PROTOCOL,
            cluster_id: state.admin_trust.document().net().0,
            name: "Rede federada".into(),
            fingerprint: crate::network_authority::anchor_fingerprint(&state.admin_trust.document()),
            card: state.admin_trust.card().unwrap(),
            organization: "Teste".into(),
            description: "Registro remoto".into(),
            rules: "- Respeite os peers".into(),
            channels: "[Discord](https://discord.example/pom)".into(),
            country_code: "BR".into(),
            country_name: "Brasil".into(),
            city: "Curitiba".into(),
            geo_label: "br.curitiba".into(),
            admission: crate::config::Admission::Automatic,
            accepted_enrollments: Default::default(),
            public_stats: false,
            lobby_chat: false,
            location: None,
            relay_hints: Vec::new(),
            directory_replicas: Vec::new(),
        };
        let record = crate::public_directory::SignedPublicDirectoryRecord::sign(
            &state.authority_signing_key,
            1,
            crate::public_directory::current_time_secs().unwrap(),
            network.clone(),
        )
        .expect("test record must be signed");
        let attacker = ed25519_dalek::SigningKey::from_bytes(&[42; 32]);
        let forged = crate::public_directory::SignedPublicDirectoryRecord::sign(
            &attacker,
            1,
            crate::public_directory::current_time_secs().unwrap(),
            network,
        )
        .expect("forged record must have a valid proof of work");
        // Only a host takes other networks' records: this one hosts while it
        // is offered the forgery, then goes back to a private network.
        let bench = state.network.profile();
        state.network.set_profile(crate::profile::NodeProfile::Admin);
        state.auth.write().await.network.listing = crate::config::NetworkListing::Public;
        state.network.relay_gate().set_reachable(true);
        let response = accept_public_directory_record(State(state.clone()), None, Json(forged)).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        state.auth.write().await.network.listing = crate::config::NetworkListing::Private;
        state.network.set_profile(bench);
        assert!(state
            .database
            .public_directory_records()
            .unwrap()
            .is_empty());

        let payload = serde_json::json!({
            "version": crate::public_directory::PUBLIC_DIRECTORY_VERSION,
            "records": [record],
        });
        let replica = Router::new()
            .route(
                "/api/public/directory/records",
                get(move || async move { Json(payload) }),
            )
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, replica).await.unwrap();
        });
        state
            .database
            .save_public_directory_settings(
                &crate::public_directory::PublicDirectorySettings::from_urls([format!(
                    "http://{address}"
                )])
                .unwrap(),
            )
            .unwrap();

        let response = public_networks(State(state.clone()), Query(PublicNetworksQuery::default()))
            .await
            .into_response();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let networks: Vec<PublicNetworkView> = serde_json::from_slice(&body).unwrap();
        assert_eq!(networks.len(), 1);
        assert_eq!(networks[0].name, "Rede federada");
        assert_eq!(networks[0].rules, "- Respeite os peers");
        assert_eq!(
            networks[0].channels,
            "[Discord](https://discord.example/pom)"
        );
        assert_eq!(networks[0].discovered_via, "directory");
        assert_eq!(state.database.public_directory_records().unwrap().len(), 1);
        server.abort();
    }

    /// A signed withdrawal supersedes the listed record: hosts keep it, the
    /// listing no longer shows the network, and the records route filters by
    /// publisher and fingerprint.
    #[tokio::test]
    async fn a_withdrawal_takes_the_network_out_of_the_listing() {
        let state = testkit::state_with("host", vec![]).await;
        state.auth.write().await.network.listing = crate::config::NetworkListing::Private;
        let document = state.admin_trust.document();
        let network = crate::public_directory::PublicDirectoryNetwork {
            withdrawn: false,
            protocol: crate::network::NETWORK_PROTOCOL,
            cluster_id: document.net().0.clone(),
            name: "Listed".into(),
            fingerprint: crate::network_authority::anchor_fingerprint(&document),
            card: document.card.clone().unwrap(),
            organization: String::new(),
            description: String::new(),
            rules: String::new(),
            channels: String::new(),
            country_code: String::new(),
            country_name: String::new(),
            city: String::new(),
            geo_label: String::new(),
            admission: crate::config::Admission::Automatic,
            accepted_enrollments: Default::default(),
            public_stats: false,
            lobby_chat: false,
            location: None,
            relay_hints: Vec::new(),
            directory_replicas: Vec::new(),
        };
        let now = crate::public_directory::current_time_secs().unwrap();
        let sign = |sequence, network| {
            crate::public_directory::SignedPublicDirectoryRecord::sign(
                &state.authority_signing_key,
                sequence,
                now,
                network,
            )
            .unwrap()
        };
        let listed = sign(1, network.clone());
        // Only a host takes records: hosting needs an admin of a public
        // network, and the listing below is read as a private one's.
        // and the bench's own profile comes back after, or a private
        // network's admin would publish its own record's withdrawal.
        let bench = state.network.profile();
        let hosting = |on: bool| {
            let state = state.clone();
            async move {
                state.network.set_profile(if on { crate::profile::NodeProfile::Admin } else { bench });
                state.network.relay_gate().set_reachable(true);
                state.auth.write().await.network.listing = if on {
                    crate::config::NetworkListing::Public
                } else {
                    crate::config::NetworkListing::Private
                };
            }
        };
        hosting(true).await;
        let accepted = accept_public_directory_record(State(state.clone()), None, Json(listed)).await;
        assert_eq!(accepted.status(), StatusCode::CREATED);
        hosting(false).await;
        let shown = |state: GatewayState| async move {
            let response =
                public_networks(State(state), Query(PublicNetworksQuery::default())).await.into_response();
            let body = axum::body::to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
            serde_json::from_slice::<Vec<PublicNetworkView>>(&body).unwrap().len()
        };
        assert_eq!(shown(state.clone()).await, 1);

        let withdrawal = sign(2, crate::public_directory::PublicDirectoryNetwork { withdrawn: true, ..network.clone() });
        hosting(true).await;
        let accepted = accept_public_directory_record(State(state.clone()), None, Json(withdrawal)).await;
        assert!(accepted.status().is_success());
        hosting(false).await;
        assert_eq!(shown(state.clone()).await, 0, "withdrawn: no longer listed");

        let filtered = |query: &str| {
            let state = state.clone();
            let uri: axum::http::Uri = format!("/records?{query}").parse().unwrap();
            let query = Query::<DirectoryRecordsQuery>::try_from_uri(&uri).unwrap();
            async move {
                let response = public_directory_records(State(state), Some(query)).await.into_response();
                let body = axum::body::to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
                let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
                value["records"].as_array().unwrap().clone()
            }
        };
        let held = filtered(&format!("fingerprints={}", network.fingerprint)).await;
        assert_eq!(held.len(), 1);
        assert_eq!(held[0]["sequence"], 2);
        assert_eq!(held[0]["network"]["withdrawn"], true);
        assert!(filtered("publishers=someone-else").await.is_empty());
    }

    /// A machine that does not host takes no record and answers only its
    /// own: another network's record is refused, and one it already held
    /// is not handed out.
    #[tokio::test]
    async fn a_machine_that_does_not_host_serves_no_other_networks_record() {
        let state = testkit::state_with("not-a-host", vec![]).await;
        // Another network's record, signed by its principal (`test_card`'s key).
        let principal = ed25519_dalek::SigningKey::from_bytes(&[77; 32]);
        let card = crate::network_authority::test_card("Other");
        let net = crate::network_authority::NetworkId::of_key(&card.key).0;
        let network = crate::public_directory::PublicDirectoryNetwork {
            withdrawn: false,
            protocol: crate::network::NETWORK_PROTOCOL,
            cluster_id: net.clone(),
            name: "Other".into(),
            fingerprint: net,
            card,
            organization: String::new(),
            description: String::new(),
            rules: String::new(),
            channels: String::new(),
            country_code: String::new(),
            country_name: String::new(),
            city: String::new(),
            geo_label: String::new(),
            admission: crate::config::Admission::Automatic,
            accepted_enrollments: Default::default(),
            public_stats: false,
            lobby_chat: false,
            location: None,
            relay_hints: Vec::new(),
            directory_replicas: Vec::new(),
        };
        let now = crate::public_directory::current_time_secs().unwrap();
        let record =
            crate::public_directory::SignedPublicDirectoryRecord::sign(&principal, 1, now, network)
                .unwrap();
        let refused = accept_public_directory_record(State(state.clone()), None, Json(record.clone())).await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        assert_eq!(testkit::body_of(refused).await["reason"], "not_hosting");
        state.database.save_public_directory_records(&[record]).unwrap();
        let response = public_directory_records(State(state.clone()), None).await.into_response();
        let body = testkit::body_of(response).await;
        assert!(body["records"].as_array().unwrap().is_empty(), "{body}");
        // A host hands the same record out: it was valid, only not served.
        state.network.set_profile(crate::profile::NodeProfile::Admin);
        state.auth.write().await.network.listing = crate::config::NetworkListing::Public;
        state.network.relay_gate().set_reachable(true);
        let response = public_directory_records(State(state.clone()), None).await.into_response();
        let body = testkit::body_of(response).await;
        assert_eq!(body["records"].as_array().unwrap().len(), 1, "{body}");
    }
}

/// A real node, assembled by hand, for the tests that exercise routes.
///
/// It exists because three modules needed the same scaffolding - `transfer`,
/// `deploy` and `webui` all test handlers that only tell the truth with a whole
/// `GatewayState` behind them. The peer table is seeded by hand and the test
/// socket is bound to loopback, so a test never announces on the LAN
/// nor bumps into a real cluster.
#[cfg(test)]
pub(crate) mod testkit {
    use super::*;
    use crate::config::Config;
    use tokio::sync::RwLock;

    /// A peer reachable at the given `gateway_port`, on loopback.
    pub(crate) fn peer(node_id: &str, hostname: &str, gateway_port: u16) -> PeerInfo {
        let authority_pubkey = hex::encode(
            ed25519_dalek::SigningKey::from_bytes(&[7; 32])
                .verifying_key()
                .as_bytes(),
        );
        PeerInfo {
            deploy_id: String::new(),
            deployment_name: String::new(),
            tls: false,
            node_id: node_id.into(),
            pubkey: authority_pubkey,
            net_id: None,
            trust_version: None,
            pom_version: String::new(),
            pom_build: String::new(),
            protocol: crate::network::NETWORK_PROTOCOL,
            relay: None,
            anon_tunnel: None,
            addr: format!("127.0.0.1:{gateway_port}"),
            addr_candidates: Vec::new(),
            model: String::new(),
            start_layer: 0,
            end_layer: 0,
            total_layers: 0,
            memory_mb: 0.0,
            last_seen: chrono::Utc::now(),
            inference_port: None,
            inference_quic_port: None,
            inference_frame_capabilities: Vec::new(),
            gateway_port: Some(gateway_port),
            gateway_quic_port: None,
            profile: crate::profile::NodeProfile::Worker,
            hostname: hostname.into(),
            capabilities: Vec::new(),
            connection_verified: true,
            disk_total_mb: 0,
            disk_free_mb: 0,
            api_keys_active: 0,
            endpoint_id: Some("peer-eu".into()),
            endpoint_addrs: Vec::new(),
            tp: None,
            runtime_capacity: Some(RuntimeCapacity {
                n_ctx: 8_192,
                max_new_tokens: 256,
            }),
            idle: false,
            lent: false,
            direct_only: false,
            instance: None,
        }
    }

    /// This node, with `peers` already in the table.
    pub(crate) async fn state_with(node_id: &str, peers: Vec<PeerInfo>) -> GatewayState {
        state_named(node_id, "", peers).await
    }

    /// A state whose local node is a secondary admin of a real test chain.
    /// The anchor belongs to another node and the local grant is signed by the
    /// principal before being applied, so changing only `profile` cannot
    /// turn this state into the principal.
    pub(crate) async fn state_with_secondary_admin(
        node_id: &str,
        peers: Vec<PeerInfo>,
    ) -> GatewayState {
        let mut state = state_with(node_id, peers).await;
        let primary_signing_key = ed25519_dalek::SigningKey::from_bytes(&[8; 32]);
        let primary = crate::network_authority::AuthorityPrincipal::from_signing_key(
            "primary",
            crate::identity::trust_peer_id(primary_signing_key.verifying_key().as_bytes()),
            &primary_signing_key,
        );
        let secondary = state.authority_principal.clone();
        let admin_trust = crate::network_authority::NetworkAuthority::bootstrap_primary_in_memory(primary.clone(),
            &primary_signing_key,
        )
        .expect("test root grant");
        admin_trust.add_admin(&primary_signing_key, secondary.clone()).expect("test secondary admin");

        state
            .network
            .set_profile(crate::profile::NodeProfile::Admin);
        state.auth.write().await.profile = crate::profile::NodeProfile::Admin;
        state.admin_trust = Arc::new(admin_trust);
        state.cluster_logs.set_admin_receiver(true);
        state.audit.set_admin_receiver(true);
        reattach_shared(&state);
        state
    }

    /// Gives `chat` an in-memory shared database of `authority`'s network,
    /// as `webui::network_sync::ensure_shared` gives an admin a file.
    pub(crate) fn attach_shared_in_memory(
        chat: &crate::network_chat::NetworkChat,
        authority: &crate::network_authority::NetworkAuthority,
        signing_key: &Arc<ed25519_dalek::SigningKey>,
        me: &crate::network_authority::AuthorityPrincipal,
    ) {
        let Some(net) = authority.network_id() else { return };
        chat.attach_shared(Arc::new(crate::network_db::SharedStore::new(
            crate::network_db::NetworkDb::in_memory(net).expect("in-memory network db"),
            authority.clone(),
            signing_key.clone(),
            me.clone(),
        )));
    }

    /// After a test swapped `state.admin_trust`: a fresh shared database of
    /// the new network.
    pub(crate) fn reattach_shared(state: &GatewayState) {
        attach_shared_in_memory(
            &state.network_chat,
            &state.admin_trust,
            &state.authority_signing_key,
            &state.authority_principal,
        );
        crate::webui::install_member_oracles(state);
    }

    /// A secondary admin with a valid trust chain, used to
    /// prove that reads depend on the local replica and not on the principal.
    pub(crate) async fn secondary_admin_state(node_id: &str) -> GatewayState {
        state_with_secondary_admin(node_id, vec![]).await
    }

    /// The same, with an **announced name** - what `node_name` in `pom.json`
    /// produces in `with_identity`, and the name by which the whole cluster calls
    /// this machine. Distinct from the operating system's raw hostname.
    pub(crate) async fn state_named(
        node_id: &str,
        hostname: &str,
        peers: Vec<PeerInfo>,
    ) -> GatewayState {
        let net = Arc::new(
            Network::testkit(
                node_id.into(), // The same key as `authority_signing_key` below: a node has a
                // single key.
                hex::encode(
                    ed25519_dalek::SigningKey::from_bytes(&[7; 32])
                        .verifying_key()
                        .as_bytes(),
                ),
                vec![],
                None,
                None,
            )
            .await
            .expect("UDP socket on an ephemeral port")
            .with_identity(crate::profile::NodeProfile::Worker, hostname.into()),
        );
        {
            let mut table = net.peers.write().await;
            for p in peers {
                table.insert(p.node_id.clone(), p);
            }
        }
        let assignment = Arc::new(RwLock::new(None));
        let database_path = std::env::temp_dir().join(format!(
            "pom-gateway-test-{}-{}.db",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        let database = Arc::new(crate::db::PomDb::open(&database_path).expect("test database"));
        let (capture, receiver) =
            crate::cluster_logs::LogCapture::new(crate::cluster_logs::LOG_CAPTURE_QUEUE_CAPACITY);
        let cluster_logs = crate::cluster_logs::ClusterLogs::new(capture, receiver);
        let authority_signing_key = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let authority_principal = crate::network_authority::AuthorityPrincipal::from_signing_key(
            node_id,
            crate::identity::trust_peer_id(authority_signing_key.verifying_key().as_bytes()),
            &authority_signing_key,
        );
        let admin_trust = crate::network_authority::NetworkAuthority::bootstrap_primary_in_memory(authority_principal.clone(),
            &authority_signing_key,
        )
        .expect("test root grant");
        // The bench's own files: what a route saves or a stop forgets never
        // lands in the configuration `POM_CONFIG` names, another test's or
        // the working directory's `pom.json`.
        let bench_dir = std::env::temp_dir().join(format!("pom-testkit-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&bench_dir).expect("testkit folder");
        let auth = Arc::new(RwLock::new(Config {
            directory_host: Default::default(),
            directory_services: Default::default(),
            no_iroh: false,
            validator: false,
            admin_delegated: false,
            memberships: Default::default(),
            serving_network: None,
            serving_quotas: Default::default(),
            retired_tls_required: (),
            saved_at: Some(bench_dir.join("pom.json")),
            gpus: None,
            thermal: Default::default(),
            cache_type_k: crate::config::KvCacheType::F16,
            cache_type_v: crate::config::KvCacheType::F16,
            profile: crate::profile::NodeProfile::Worker,
            setup_pending: false,
            quic_enabled: false,
            cluster_logs_enabled: false,
            network_chat_enabled: false,
            cluster_logs_min_level: Default::default(),
            node_name: None,
            huggingface_token: None,
            slot_save_path: None,
            slot_persist_prefix_cache: false,
            slot_auto_max_bytes: None,
            slot_auto_ttl_secs: None,
            cache_ram_mib: None,
            connection_key: "chave".into(),
            gateway_port: 8080,
            admin_exposure: Default::default(),
            admin_access_token: None,
            admin_password_default: false,
            p2p_port: 42777,
            inference_port: None,
            bootstrap_nodes: vec![],
            relay_peers: vec![],
            relay: Default::default(),
            advertise_addr: None,
            advertise_only: false,
            api_keys: vec![],
            blocked_nodes: vec![],
            model_dirs: None,
            shard_dir: None,
            workspace_root: None,
            shard_max_gb: crate::storage::DEFAULT_SHARD_MAX_GB,
            network: Default::default(),
            resources: Default::default(),
            setup_model: None,
            first_run_guide: None,
        }));
        let (network_chat, _) =
            crate::network_chat::NetworkChat::new(database.clone(), auth.clone(), false);
        let authority_signing_key = Arc::new(authority_signing_key);
        attach_shared_in_memory(&network_chat, &admin_trust, &authority_signing_key, &authority_principal);
        let plugins = crate::plugins::PluginManager::runtime(node_id);
        let pom_core_update = crate::pom_core_update::PomCoreUpdater::runtime(plugins.clone());
        let state = GatewayState {
            network: net.clone(),
            ollama: Arc::new(OllamaClient::new("http://127.0.0.1:1")),
            default_model: String::new(),
            local_assignment: assignment.clone(),
            loads: Arc::new(LoadTracker::new()),
            prefix_cache: crate::prefix_cache::PrefixCache::default_arc(),
            prefix_disk: None,
            adaptive_chunk_tuner: crate::gateway::AdaptiveChunkTuner::default_arc(),
            peer_http: Arc::new(crate::peer_client::PeerClients::new(
                std::time::Duration::from_secs(600),
            )),
            admission_health: Default::default(),
            runtime: NodeRuntime::new_with_last_slice_path(
                net,
                assignment,
                bench_dir.join("pom.json.last-slice.json"),
            ),
            audit: crate::reqlog::AuditLog::new(database.clone()),
            plugins,
            mcp: Default::default(),
            pom_core_update,
            providers: Arc::new(crate::providers::Providers::new(
                database.clone(),
                &authority_signing_key,
            )),
            mcp_servers: Arc::new(crate::mcp_servers::McpServers::new(
                database.clone(),
                &authority_signing_key,
            )),
            database,
            gateway_port: 8080,
            auth,
            admin_trust: Arc::new(admin_trust),
            authority_signing_key,
            authority_principal,
            admin_sessions: Arc::new(tokio::sync::Mutex::new(Default::default())),
            transfers: Default::default(),
            reply_inbox: crate::direct::ReplyInbox::new(),
            tunnel_tx: None,
            tls_server: None,
            quic_server: None,
            quic_port: None,
            cluster_logs,
            network_chat,
            cluster_cache: Arc::new(Mutex::new(Default::default())),
            model_service: Arc::new(crate::model_provider_backend::ModelService::new(Arc::new(
                crate::huggingface::HuggingFaceProvider::new(),
            ))),
            pkarr_publisher: None,
            restart_needed: false,
            session_pins: Default::default(),
        };
        crate::webui::install_member_oracles(&state);
        state
    }

    /// Approves `node_id` with `role` on `state`'s admission list, as an
    /// admin's decision does.
    pub(crate) fn admit(state: &GatewayState, node_id: &str, role: crate::config::EnrollmentRole) {
        state.network_chat.request_admission(node_id, Default::default(), role).expect("admission request");
        assert!(state
            .network_chat
            .decide_admission(node_id, Some(crate::network_lobby::AdmissionStatus::Approved)));
    }

    /// What an admin answered `state`'s node about `peer`: a member with
    /// `role`, consuming or not.
    pub(crate) fn answered(
        state: &GatewayState,
        peer: &PeerInfo,
        role: crate::config::EnrollmentRole,
        consume: bool,
    ) {
        state.network.note_member_status(
            &peer.node_id,
            &peer.pubkey,
            crate::network::MemberStatus { member: true, role: Some(role), consume },
        );
    }

    /// A node configuration with speculative decoding turned on - the
    /// operator's switch that the gateway reads before each generation.
    pub(crate) fn spec_config() -> crate::runtime::NodeConfig {
        crate::runtime::NodeConfig {
            deploy_id: String::new(),
            model_path: String::new(),
            mmproj_path: None,
            mtp_draft_path: None,
            model_label: "lab".into(),
            deployment_name: "lab".into(),
            start_layer: 0,
            end_layer: 1,
            total_layers: 2,
            peer_count: 2,
            peer_index: 0,
            primary: true,
            inference_service: None,
            engine_settings: Default::default(),
            inference_role: Default::default(),
            prefill_min_tokens: None,
            inference_port: 8181,
            n_gpu_layers: 0,
            gpus: None,
            n_ctx: 8192,
            offload_kqv: true,
            hidden_state_dtype: crate::wire::WireDtype::F16,
            cache_type_k: crate::config::KvCacheType::F16,
            cache_type_v: crate::config::KvCacheType::F16,
            slot_save_path: None,
            cache_ram_mib: None,
            fit_memory: true,
            fit_memory_margin_mb: crate::runtime::DEFAULT_FIT_MEMORY_MARGIN_MB,
            n_batch: 512,
            n_ubatch: llama_engine::DEFAULT_N_UBATCH,
            max_sessions: 1,
            batching_enabled: true,
            max_queue_requests: 128,
            batch_window_ms: 4,
            max_batch_sequences: u32::MAX,
            max_batch_tokens: u32::MAX,
            prefill_chunk_tokens: crate::prefill::DEFAULT_CHUNK_TOKENS,
            prefill_max_inflight_chunks:
                crate::prefill::PrefillOverlapWindow::DEFAULT_MAX_INFLIGHT_CHUNKS as u32,
            max_new_tokens: 256,
            temperature: 0.7,
            top_p: 0.9,
            top_k: 40,
            repeat_penalty: 1.15,
            repeat_last_n: 64,
            presence_penalty: 0.0,
            frequency_penalty: 0.0,
            min_p: 0.0,
            seed: llama_engine::llm::DEFAULT_SAMPLER_SEED,
            dry_multiplier: 0.0,
            dry_base: 1.75,
            dry_allowed_length: 2,
            dry_penalty_last_n: 1024,
            reasoning_budget: -1,
            chat_template: None,
            no_thinking: true,
            single_peer: false,
            no_embeddings: false,
            speculative_decoding_enabled: true,
            mtp_enabled: false,
            mtp_draft_tokens: 3,
            mtp_min_probability: 0.0,
            mtp_cpu_fallback_enabled: true,
            mtp_placement: Default::default(),
            moe_experts_in_ram: false,
            moe_cache_mib: 0,
            adaptive_prefill_chunks: true,
            unload_if_idle: false,
            yield_gpu_to_images: false,
            yield_gpu_to_jupyter: false,
            idle_minutes: 60,
            tp: None,
            speculative_k: 4,
            speculative_lookup_window: 3,
        }
    }

    /// Makes the state know an address of itself that really answers.
    ///
    /// The direct reply only exists when the tail has somewhere to deliver to
    /// (`DirectReply::new`), and the address comes from `self_reply_hosts` + the
    /// `gateway_port`. Without a server there, a test's direct mode would wait for the
    /// whole frame's deadline.
    pub(crate) async fn with_self_reachable_gateway(mut state: GatewayState) -> GatewayState {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let inbox = state.reply_inbox.clone();
        let router = axum::Router::new().route(
            crate::direct::RELAY_RESULT_PATH,
            axum::routing::post(move |body: Bytes| {
                let inbox = inbox.clone();
                async move { crate::direct::handle_relay_result(&inbox, body) }
            }),
        );
        let inbox = state.reply_inbox.clone();
        let router = router.route(
            crate::direct::REMOTE_STREAM_RESULT_PATH,
            axum::routing::post(move |body: Bytes| {
                let inbox = inbox.clone();
                async move { crate::direct::handle_remote_stream_result(&inbox, body).await }
            }),
        );
        tokio::spawn(async move {
            let _ = axum::serve(listener, router).tcp_nodelay(true).await;
        });

        state.gateway_port = port;
        let net = Network::testkit("eu".into(), "pk".into(), vec![], None, Some(port))
            .await
            .expect("UDP socket on an ephemeral port");
        // First in the `self_reply_hosts` list, so the tail hits on the
        // first try instead of waiting for the timeout of a LAN IP.
        net.set_advertise_addr(Some("127.0.0.1:42777"));
        {
            let old_ones = state.network.peers.read().await.clone();
            *net.peers.write().await = old_ones;
        }
        state.network = Arc::new(net);
        state
    }

    /// The JSON body of a response, so the test can assert on it.
    pub(crate) async fn body_of(response: axum::response::Response) -> serde_json::Value {
        let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
            .await
            .expect("readable body");
        serde_json::from_slice(&bytes).expect("JSON body")
    }
}
