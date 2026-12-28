use super::super::*;

/// Routes for operating the local machine and preparing models. The
/// middleware keeps authorization for `worker` and `admin` independent of this
/// presentation grouping.
pub(super) fn routes() -> Router<GatewayState> {
    Router::new()
        .route("/api/ui/models", get(models))
        .route("/api/ui/logs/read", get(logs_read))
        .route("/api/ui/discovery", get(discovery_status))
        .route("/api/ui/models/delete", post(delete_model))
        .route("/api/ui/models/rescan", post(rescan_models))
        .route("/api/ui/paths", get(get_paths).post(save_paths))
        .route("/api/ui/thermal", get(get_thermal).post(save_thermal))
        .route(
            "/api/ui/cache-types",
            get(get_cache_types).post(save_cache_types),
        )
        .route("/api/ui/network/advertise-addr", post(save_advertise_addr))
        .route(
            "/api/ui/instances",
            get(crate::instances::http::list).post(crate::instances::http::add),
        )
        .route(
            "/api/ui/instances/remove",
            post(crate::instances::http::remove_route),
        )
        .route("/api/ui/network/node-name", post(save_node_name))
        .route(
            "/api/ui/network/admin-delegation",
            post(save_admin_delegation),
        )
        .route(
            "/api/ui/network/transport",
            get(get_transport).post(save_transport),
        )
        .route("/api/ui/guide", get(get_guide).post(update_guide))
        .route("/api/ui/machine/backup", post(super::super::backup::make_backup))
        .route(
            "/api/ui/machine/restore",
            post(super::super::backup::restore_backup)
                .layer(axum::extract::DefaultBodyLimit::max(super::super::backup::MAX_RESTORE_BYTES)),
        )
        .route(
            "/api/ui/appearance",
            get(get_appearance).post(save_appearance),
        )
        .route(
            "/api/ui/appearance/images",
            post(upload_image).layer(axum::extract::DefaultBodyLimit::max(MAX_IMAGE_BYTES)),
        )
        .route(
            "/api/ui/appearance/images/:id",
            get(get_image).delete(delete_image),
        )
        .route(
            "/api/ui/branding",
            get(get_branding).post(save_branding).delete(reset_branding),
        )
        .route(
            "/api/ui/branding/images/:slot",
            post(upload_branding_image)
                .delete(delete_branding_image)
                .layer(axum::extract::DefaultBodyLimit::max(MAX_BRANDING_IMAGE_BYTES)),
        )
        .route("/api/ui/network/relay", get(get_relay).post(save_relay))
        .route(
            "/api/ui/network/directory-host",
            get(crate::directory_hosts::get_directory_host)
                .post(crate::directory_hosts::save_directory_host),
        )
        .route("/api/ui/plan", post(plan_split_endpoint))
        .route("/api/ui/model-identity", post(model_identity))
        .route("/api/ui/model-metadata", post(model_metadata))
        .route("/api/ui/model-chat-template", post(model_chat_template))
        .route("/api/ui/model-layer-options", post(model_layer_options))
        .route("/api/ui/slice-ranges", post(slice_ranges))
        .route("/api/ui/slice", post(slice_locally))
        .route("/api/ui/slice/plan", post(slice_plan))
        .route("/api/ui/tp/check", post(tp_check))
        .route("/api/ui/jobs", get(list_jobs))
        .route("/api/ui/jobs/:id", get(job_status))
}
