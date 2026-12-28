//! The network's card, as the interface sees it: the public settings the
//! principal signs (`network_authority::NetworkCard`), re-signed when a
//! saved setting it carries changes, and handed out for a private network to
//! be imported elsewhere (`webui/networks.rs`).

use super::*;

/// What `GET /api/ui/network/card` answers.
#[derive(Debug, Serialize)]
pub struct NetworkCardView {
    /// A file name for the download.
    pub filename: String,
    pub card: crate::network_authority::NetworkCard,
    /// The connection key, only to the principal and only for a network that
    /// is not public: whoever imports the card of a private network still asks
    /// admission, but an operator handing a machine both is a choice of theirs.
    pub connection_key: Option<String>,
    pub listing: crate::config::NetworkListing,
}

/// Brings the card in line with the saved settings (name, organization,
/// listing, admission, connections, relay hints), re-signing it on the
/// principal. `Ok(false)` when nothing changed or this node is not the
/// network's principal.
pub(crate) async fn refresh_card(state: &GatewayState) -> anyhow::Result<bool> {
    if state.admin_trust.principal().pubkey != state.authority_principal.pubkey {
        return Ok(false);
    }
    let fields = {
        let config = state.auth.read().await;
        crate::network_authority::CardFields::from_settings(&config.network, &config.relay_peers)
    };
    if fields.name.is_empty() {
        return Ok(false);
    }
    let changed = state
        .admin_trust
        .refresh_card(&state.authority_signing_key, fields)?;
    if changed {
        crate::admin::publish_chain_version(state);
        super::feed_changed();
    }
    Ok(changed)
}

fn refusal(status: StatusCode, reason: &'static str, message: &str) -> Response {
    (status, Json(json!({ "error": message, "reason": reason }))).into_response()
}

/// `GET /api/ui/network/card`: the own network's signed card.
pub(crate) async fn network_card(State(state): State<GatewayState>) -> Response {
    if let Err(error) = refresh_card(&state).await {
        warn!("could not bring the network card up to date: {error:#}");
    }
    let Some(card) = state.admin_trust.card() else {
        return refusal(
            StatusCode::CONFLICT,
            "card_unavailable",
            "this network has no signed card yet",
        );
    };
    let principal = super::local_is_primary(&state).await;
    let (listing, connection_key) = {
        let config = state.auth.read().await;
        (
            config.network.listing,
            (principal && config.network.listing != crate::config::NetworkListing::Public)
                .then(|| config.connection_key.clone())
                .filter(|key| !key.is_empty()),
        )
    };
    Json(NetworkCardView {
        filename: format!("{}-network-card.json", crate::brand::slug()),
        card,
        connection_key,
        listing,
    })
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::testkit::{body_of, state_with};
    use axum::{body::Body, http::Request as HttpRequest};
    use tower::ServiceExt;

    fn app(state: GatewayState) -> Router {
        Router::new()
            .merge(crate::webui::routes())
            .with_state(state.clone())
            .layer(axum::middleware::from_fn_with_state(
                state,
                crate::gateway::require_admin_for_surface,
            ))
    }

    fn get_card() -> HttpRequest<Body> {
        let mut request = HttpRequest::get("/api/ui/network/card")
            .header("authorization", "Bearer chave")
            .body(Body::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(crate::serve::PeerAddr("127.0.0.1:4321".parse().unwrap()));
        request
    }

    #[tokio::test]
    async fn the_principal_hands_out_the_card_and_the_private_key() {
        let state = state_with("ksia", vec![]).await;
        {
            let mut config = state.auth.write().await;
            config.profile = crate::profile::NodeProfile::Admin;
            config.network.public_name = "Rede local".into();
        }
        let response = app(state.clone()).oneshot(get_card()).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = body_of(response).await;
        assert_eq!(body["card"]["name"], "Rede local");
        assert_eq!(body["connection_key"], "chave");
        let card: crate::network_authority::NetworkCard =
            serde_json::from_value(body["card"].clone()).unwrap();
        crate::network_authority::verify_card(&card).unwrap();
    }

    #[tokio::test]
    async fn a_rename_raises_the_card_and_an_unrelated_edit_does_not() {
        let state = state_with("ksia", vec![]).await;
        state.auth.write().await.network.public_name = "first".into();
        refresh_card(&state).await.unwrap();
        let first = state.admin_trust.card().unwrap();
        state.auth.write().await.network.description = "nothing the card carries".into();
        assert!(!refresh_card(&state).await.unwrap());
        assert_eq!(state.admin_trust.card().unwrap().seq, first.seq);
        state.auth.write().await.network.public_name = "second".into();
        assert!(refresh_card(&state).await.unwrap());
        let second = state.admin_trust.card().unwrap();
        assert_eq!(second.name, "second");
        assert_eq!(second.seq, first.seq + 1);
    }
}
