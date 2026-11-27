pub mod events;
pub mod graph;
pub mod requests;

use axum::{
    response::Html,
    routing::{get, post, put},
    Json, Router,
};
use serde::Serialize;

use crate::state::AppState;

const INDEX_HTML: &str = include_str!("../ui.html");

#[derive(Debug, Serialize)]
struct Health {
    status: &'static str,
    service: &'static str,
    version: &'static str,
    build: &'static str,
}

async fn health() -> Json<Health> {
    Json(Health {
        status: "ok",
        service: "seedha-api",
        version: env!("CARGO_PKG_VERSION"),
        build: option_env!("SEEDHA_BUILD_SHA").unwrap_or("dev"),
    })
}

async fn index() -> Html<&'static str> {
    Html(INDEX_HTML)
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/api/health", get(health))
        .route("/api/requests", post(requests::create))
        .route("/api/requests/{id}", get(requests::get_one))
        .route("/api/requests/{id}/events", get(events::stream))
        .route("/api/requests/{id}/cancel", post(requests::cancel))
        .route("/api/graph", get(graph::list))
        .route("/api/graph/entry-points/{id}", put(graph::update))
        .with_state(state)
}
