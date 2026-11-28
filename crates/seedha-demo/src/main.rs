mod events;
mod model;
mod script;
mod state;
mod tts;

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
        std::env::var("LLAMA_BASE_URL").unwrap_or_else(|_| "http://127.0.0.1:11435".to_string());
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
        .route("/audio/generated/{file}", get(generated_audio))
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

    serve_wav(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/audio")
            .join(&file),
    )
}

async fn generated_audio(Path(file): Path<String>) -> Response {
    if !safe_generated_name(&file) {
        return StatusCode::NOT_FOUND.into_response();
    }

    serve_wav(tts::generated_dir().join(&file))
}

fn serve_wav(path: PathBuf) -> Response {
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

fn safe_generated_name(name: &str) -> bool {
    name.starts_with("reply-") && safe_audio_name(name)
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
    let history = if state.is_running() {
        state.history().await
    } else {
        Vec::new()
    };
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

#[derive(serde::Deserialize)]
struct StartRequest {
    #[serde(default)]
    prompt: String,
}

async fn start(State(state): State<AppState>, Json(body): Json<StartRequest>) -> StatusCode {
    if !state.try_start() {
        return StatusCode::CONFLICT;
    }

    let request = script::clean_request(&body.prompt);
    state.reset().await;
    let state = state.clone();
    tokio::spawn(async move {
        script::run_demo(state.clone(), request).await;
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
    use super::{safe_audio_name, safe_generated_name};

    #[test]
    fn audio_names_are_flat_wav_files() {
        assert!(safe_audio_name("ivr-root.wav"));
        assert!(!safe_audio_name("../x.wav"));
        assert!(!safe_audio_name("a/b.wav"));
        assert!(!safe_audio_name("x.txt"));
    }

    #[test]
    fn generated_names_are_flat_reply_wav_files() {
        assert!(safe_generated_name(
            "reply-2f1c9b1e-6a1a-4b7e-9a2d-3c4e5f6a7b8c.wav"
        ));
        assert!(!safe_generated_name("../x.wav"));
        assert!(!safe_generated_name("a/b.wav"));
        assert!(!safe_generated_name("x.wav"));
        assert!(!safe_generated_name("reply-.txt"));
    }

    #[tokio::test]
    async fn the_page_has_the_two_orb_stage() {
        let body = super::index().await.0;

        assert!(body.contains(">ASSISTANT<"));
        assert!(body.contains(">PRIYA<"));
        assert!(body.contains("id=\"status\""));
        assert!(body.contains("id=\"transcript-button\""));
        assert!(body.contains("id=\"intake\""));
        assert!(body.contains("id=\"request\""));
        assert!(body.contains("id=\"connect\""));
        assert!(body.contains("id=\"keypad\""));
        assert!(body.contains("playDtmf"));
        assert!(body.contains("createAnalyser"));
        assert!(body.contains("AudioContext"));
        assert!(body.contains("id=\"result-complaint\""));
        assert!(body.contains("id=\"result-replay\""));
        assert!(body.contains("id=\"result-new\""));
        assert!(body.contains("class=\"disclosure\""));
        assert!(body.contains("Synthetic demo. No live call."));
        assert!(body.contains(
            "const KEYPAD_KEYS = [\"1\", \"2\", \"3\", \"4\", \"5\", \"6\", \"7\", \"8\", \"9\"];"
        ));
        assert!(!body.contains("id=\"start\""));
        assert!(!body.contains("lines-chip"));
        assert!(!body.contains("class=\"history\""));
        assert!(!body.contains("id=\"ivr-pill\""));
        assert!(!body.contains("meta-chip"));
        assert!(!body.contains("drawer-path"));
        assert!(!body.contains("intake-sub"));
        assert!(!body.contains("DEMO OUTCOME"));
        assert!(body.contains("id=\"hold-audio\""));
        assert!(body.contains("startHoldAudio"));
        assert!(body.contains("stopHoldAudio"));
        assert!(body.contains("body.result-open .orb-meta"));
        assert!(body.contains("drawer-tool"));
        assert!(body.contains("case \"tool\":"));
        assert!(!body.contains("request-strip"));
        assert!(!body.contains("caption-meta"));
        assert!(body.contains("class=\"sr-only\""));
        assert!(body.contains("id=\"caption-speaker\""));
    }
}
