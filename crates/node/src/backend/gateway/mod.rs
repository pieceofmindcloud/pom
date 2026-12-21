pub(crate) use crate::auth::AuthState;
pub(crate) use crate::model::LayerAssignment;
pub(crate) use crate::network::{Network, PeerInfo, RuntimeCapacity};
pub(crate) use crate::ollama::OllamaClient;
pub(crate) use crate::pipeline::{LoadTracker, PipelinePlan};
pub(crate) use crate::runtime::NodeRuntime;
pub(crate) use crate::{admin, session};
pub(crate) use anyhow::Result;
pub(crate) use axum::{
    body::Bytes,
    extract::{FromRequestParts, Query, Request, State},
    http::{header, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
pub(crate) use serde::{Deserialize, Serialize};
pub(crate) use std::sync::Arc;
pub(crate) use std::time::{Duration, Instant};
pub(crate) use tokio::sync::{mpsc, Mutex};
pub(crate) use tracing::{debug, info, warn};
pub(crate) use uuid::Uuid;

#[path = "budget.rs"]
mod budget;
#[path = "generation.rs"]
mod generation;
#[path = "http.rs"]
mod http;
#[path = "state.rs"]
mod state;
#[path = "tests.rs"]
mod tests;

pub(super) use budget::*;
pub(super) use generation::*;
pub(crate) use generation::stop_generations_through;
pub(crate) use http::*;
pub(super) use state::*;

#[cfg(test)]
pub(crate) use tests::testkit;

/// The context window a remote membership's peers announce for `model`
/// (plan task 4.2): read from that network's own peers, never this node's
/// runtime. `None` while a peer's capacity is pending or nobody announces it.
pub(crate) fn context_length_from_peers(peers: &[PeerInfo], model: &str) -> Option<u32> {
    match state::runtime_capacity_from_peers(peers, model) {
        (_, true) => None,
        (capacity, false) => capacity.map(|current| current.n_ctx),
    }
}
