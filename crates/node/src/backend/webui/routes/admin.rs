use super::super::*;

/// Administrative and lifecycle routes. The effective authorization remains
/// in the gateway middleware and in the handlers' operational policies.
pub(super) fn routes() -> Router<GatewayState> {
    Router::new()
        .route(
            "/api/ui/access",
            get(admin_access_info).post(save_admin_access),
        )
        .route("/api/ui/access/password", post(change_admin_password))
        .route("/api/ui/network/settings", post(save_network_settings))
        .route("/api/ui/payments", get(crate::payments::runtime::overview))
        .route(
            "/api/ui/payments/grant",
            post(crate::payments::runtime::grant_route),
        )
        .route(
            "/api/ui/payments/decide",
            post(crate::payments::runtime::decide_credit),
        )
        .route("/api/ui/network/quic", post(save_quic))
        .route("/api/ui/network/lan-window", post(save_lan_window))
        .route("/api/ui/network/logs", post(save_cluster_logs))
        .route("/api/ui/network/chat", post(save_network_chat))
        .route("/api/ui/cluster-logs", get(cluster_logs))
        .route("/api/ui/cluster-console", get(cluster_console))
        .route(
            "/api/ui/deploy/capacity-preview",
            post(capacity_preview_endpoint),
        )
        .route("/api/ui/apply", post(apply))
        .route(
            "/api/ui/components/apply",
            post(crate::components::apply_route),
        )
        .route(
            "/api/ui/components/release",
            post(crate::components::release_route),
        )
        .route(
            "/api/ui/image-deploy",
            post(crate::components::image_deploy_route),
        )
        .route(
            "/api/ui/image-deploy/plan",
            post(crate::image_plan::plan_route),
        )
        .route(
            "/api/ui/image-deploy/:deploy_id/add",
            post(crate::image_plan::add_route),
        )
        .route(
            "/api/ui/image-deploy/:deploy_id/remove",
            post(crate::image_plan::remove_route),
        )
        .route(
            "/api/ui/image-deploy/:deploy_id/redeploy",
            post(crate::image_plan::redeploy_route),
        )
        .route(
            "/api/ui/image-undeploy",
            post(crate::components::image_undeploy_route),
        )
        .route(
            "/api/ui/image-deployments",
            axum::routing::get(crate::components::image_deployments_route),
        )
        .route("/api/ui/audio/apply", post(crate::audio::apply_route))
        .route("/api/ui/audio/release", post(crate::audio::release_route))
        .route("/api/ui/audio-deploy", post(crate::audio::deploy_route))
        .route("/api/ui/audio-undeploy", post(crate::audio::undeploy_route))
        .route(
            "/api/ui/audio-deployments",
            axum::routing::get(crate::audio::deployments_route),
        )
        .route(
            "/api/ui/audio-machines",
            axum::routing::get(crate::audio::machines_route),
        )
        .route("/api/ui/launch", post(launch))
        .route("/api/ui/stop-inference", post(stop_inference))
        .route("/api/ui/unload", post(unload_model))
        .route("/api/ui/kv-cache/clear", post(clear_kv_cache))
        .route("/api/ui/reconfigure", post(reconfigure))
        .route("/api/ui/release", post(release_slice))
        .route("/api/ui/release/candidate", get(release_candidate))
        .route("/api/ui/network/leave", post(leave_network_and_reset))
        .route("/api/ui/memberships", get(list_memberships))
        .route(
            "/api/ui/memberships/:id",
            axum::routing::put(update_membership).delete(delete_membership),
        )
        .route("/api/ui/memberships/:id/unload", post(unload_membership))
        .route("/api/ui/memberships/:id/network", get(membership_network))
        .route(
            "/api/ui/memberships/:id/verification",
            get(crate::attestation::visitor_job::verification),
        )
        .route(
            "/api/ui/memberships/verification-work",
            get(crate::attestation::visitor_job::work),
        )
        .route(
            "/api/ui/answer-reports",
            get(crate::attestation::reports::list),
        )
        .route(
            "/api/ui/answer-reports/:rid/rerun",
            post(crate::attestation::reports::rerun),
        )
        .route(
            "/api/ui/memberships/notices",
            get(crate::network_journal::notices),
        )
        .route(
            "/api/ui/memberships/journal/:id",
            get(crate::network_journal::list),
        )
        .route(
            "/api/ui/memberships/ended/:id",
            axum::routing::delete(dismiss_ended),
        )
        .route("/api/ui/network/join", post(join_network))
        .route(
            "/api/ui/network/admissions",
            get(admissions).post(decide_admission),
        )
        .route("/api/ui/leave", post(leave_network))
        .route("/api/ui/rejoin", post(rejoin_network))
        .route("/api/ui/requests", get(crate::reqlog::list_requests))
        .route("/api/ui/requests/stats", get(crate::reqlog::stats_requests))
        .route(
            "/api/ui/plugins/activate",
            post(crate::plugins::activate_plugin),
        )
        .route(
            "/api/ui/plugins/:code/refresh",
            post(crate::plugins::refresh_plugin),
        )
        .route(
            "/api/ui/plugins/:code/deactivate",
            post(crate::plugins::deactivate_plugin),
        )
        .route(
            "/api/ui/plugins/:code/update/check",
            post(crate::plugins::check_plugin_update),
        )
        .route(
            "/api/ui/plugins/:code/update/apply",
            post(crate::plugins::apply_plugin_update),
        )
        .route(
            "/api/ui/plugins/dev-sources",
            get(crate::plugins::list_development_plugin_sources),
        )
        .route(
            "/api/ui/plugins/dev-sources/:repository/rebuild-install",
            post(crate::plugins::rebuild_install_development_plugin),
        )
        .route(
            "/api/ui/plugins/github-repositories",
            get(crate::plugins::list_github_repositories)
                .post(crate::plugins::add_github_repository),
        )
        .route(
            "/api/ui/plugins/github-repositories/:id/refresh",
            post(crate::plugins::refresh_github_repository),
        )
        .route(
            "/api/ui/plugins/github-repositories/:id/install",
            post(crate::plugins::install_github_repository_release),
        )
        .route(
            "/api/ui/plugins/github-repositories/:id",
            axum::routing::delete(crate::plugins::remove_github_repository),
        )
        .route(
            "/api/ui/plugins/checkout",
            post(crate::plugins::start_plugin_checkout),
        )
        .route(
            "/api/ui/plugins/:code/preferences",
            post(crate::plugins::save_plugin_preferences),
        )
        // Web interface served by the plugin itself (see `crate::plugin_proxy`).
        // Uploads cross the proxy, so the body does not have the default cap.
        .route(
            "/api/ui/plugins/:code/proxy",
            axum::routing::any(crate::plugin_proxy::plugin_proxy)
                .layer(axum::extract::DefaultBodyLimit::disable()),
        )
        .route(
            "/api/ui/plugins/:code/proxy/",
            axum::routing::any(crate::plugin_proxy::plugin_proxy)
                .layer(axum::extract::DefaultBodyLimit::disable()),
        )
        .route(
            "/api/ui/plugins/:code/proxy/*path",
            axum::routing::any(crate::plugin_proxy::plugin_proxy)
                .layer(axum::extract::DefaultBodyLimit::disable()),
        )
        .route(
            "/api/ui/pom-update/check",
            post(crate::pom_core_update::check_pom_update),
        )
        .route(
            "/api/ui/pom-update/apply",
            post(crate::pom_core_update::apply_pom_update),
        )
        .merge(crate::deploy::routes())
        .merge(crate::model_provider_backend::routes())
        .merge(crate::devupdate::router())
        .merge(crate::provider_settings::routes())
        .merge(crate::mcp_server_settings::routes())
        .merge(crate::workspace_view::routes())
}
