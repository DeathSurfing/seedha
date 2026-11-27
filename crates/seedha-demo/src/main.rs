mod events;
mod model;
mod script;
mod state;

use std::{convert::Infallible, path::PathBuf, sync::Arc};

use axum::{
    extract::{Path, State},
    http::{header, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        Html, IntoResponse, Response,
    },
    routing::{get, post},
    Json, Router,
};
use futures_core::Stream;
use serde::Serialize;
use tokio::sync::broadcast;

use crate::{
    events::DemoEvent,
    model::{LlamaCppClient, ModelClient, ScriptedModel},
    state::AppState,
};

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let base_url =
        std::env::var("LLAMA_BASE_URL").unwrap_or_else(|_| "http://127.0.0.1:11434".to_string());
    let model_hint = std::env::var("LLAMA_MODEL").unwrap_or_default();

    let client: Arc<dyn ModelClient> = match LlamaCppClient::connect(&base_url, &model_hint).await {
        Some(client) => Arc::new(client),
        None => {
            eprintln!("llama.cpp not reachable at {base_url}, using the scripted model");
            Arc::new(ScriptedModel)
        }
    };

    println!("seedha demo model: {}", client.name());

    let state = AppState::new(client);

    let app = Router::new()
        .route("/", get(index))
        .route("/audio/{file}", get(audio))
        .route("/api/health", get(health))
        .route("/api/state", get(current_state))
        .route("/api/events", get(event_stream))
        .route("/api/demo/start", post(start))
        .route("/api/demo/reset", post(reset))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind("0.0.0.0:8080")
        .await
        .expect("bind 8080");

    println!("open http://localhost:8080");

    axum::serve(listener, app).await.expect("serve");
}

async fn index() -> Html<&'static str> {
    Html(include_str!("ui.html"))
}

async fn audio(Path(file): Path<String>) -> Response {
    if !safe_audio_name(&file) {
        return StatusCode::NOT_FOUND.into_response();
    }

    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/audio")
        .join(&file);

    match std::fs::read(path) {
        Ok(bytes) => ([(header::CONTENT_TYPE, "audio/wav")], bytes).into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

fn safe_audio_name(name: &str) -> bool {
    name.ends_with(".wav")
        && !name.contains("..")
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '.')
}

#[derive(Serialize)]
struct Health {
    status: &'static str,
    service: &'static str,
}

async fn health() -> Json<Health> {
    Json(Health {
        status: "ok",
        service: "seedha-demo",
    })
}

#[derive(Serialize)]
struct StateResponse {
    model: String,
    running: bool,
    events: Vec<DemoEvent>,
}

async fn current_state(State(state): State<AppState>) -> Json<StateResponse> {
    Json(StateResponse {
        model: state.model().name().to_string(),
        running: state.is_running(),
        events: state.history().await,
    })
}

async fn event_stream(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let history = state.history().await;
    let mut receiver = state.subscribe();

    let stream = async_stream::stream! {
        for event in history {
            yield Ok(Event::default()
                .event("demo")
                .json_data(event)
                .expect("serializable"));
        }

        loop {
            match receiver.recv().await {
                Ok(event) => yield Ok(Event::default()
                    .event("demo")
                    .json_data(event)
                    .expect("serializable")),
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    };

    Sse::new(stream).keep_alive(KeepAlive::default())
}

async fn start(State(state): State<AppState>) -> StatusCode {
    if !state.try_start() {
        return StatusCode::CONFLICT;
    }

    let state = state.clone();
    tokio::spawn(async move {
        script::run_demo(state.clone()).await;
        state.stop();
    });

    StatusCode::ACCEPTED
}

async fn reset(State(state): State<AppState>) -> StatusCode {
    if state.is_running() {
        return StatusCode::CONFLICT;
    }

    state.reset().await;
    StatusCode::OK
}

#[cfg(test)]
mod tests {
    use super::safe_audio_name;

    #[test]
    fn audio_names_are_flat_wav_files() {
        assert!(safe_audio_name("ivr-root.wav"));
        assert!(!safe_audio_name("../x.wav"));
        assert!(!safe_audio_name("a/b.wav"));
        assert!(!safe_audio_name("x.txt"));
    }
}
