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

const INDEX_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>Seedha</title>
</head>
<body>
  <main>
    <h1>Seedha</h1>
    <p>The live view lands in the next PR.</p>
  </main>
</body>
</html>
"#;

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
