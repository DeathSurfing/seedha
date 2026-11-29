mod app;
mod audio;
mod clips;
mod detector;
mod events;
mod evidence;
mod flow;
mod planner;
mod tts;

use std::{convert::Infallible, path::PathBuf};

use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        Html, IntoResponse, Response,
    },
    routing::{get, post},
    Json, Router,
};
use futures_core::Stream;
use seedha_line_protocol::{
    decode_audio, AgentCommand, AgentRole, LineEvent, AGENT_HEADER, OBSERVER_HEADER,
    PROTOCOL_VERSION,
};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::{
    app::{AppState, Command, RoleSession},
    clips::Clips,
    evidence::Evidence,
};

const DEFAULT_REQUEST: &str = "My Airtel broadband has been down for three days, and the router shows a red light. I have restarted it twice. Please get me a line test and a credit note for the three days.";

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let clips = Clips::load();
    for id in [
        "agent-disclosure",
        "ivr-root",
        "ivr-technical",
        "ivr-retention",
        "ivr-sales",
        "ivr-billing",
        "ivr-complaint",
        "hold",
    ] {
        clips.get(id);
    }

    let state = AppState::new(clips);
    println!("seedha line: {}", state.line_url);
    println!("observer token: {}", state.observer_token);
    println!(
        "detector: {} at {}",
        if state.detector_enabled {
            "on"
        } else {
            "bypassed"
        },
        state.detector_url
    );
    if let Some(reason) = &state.detector_bypass {
        println!("detector bypass: {reason}");
    }

    let app = Router::new()
        .route("/", get(index))
        .route("/audio/{file}", get(audio_file))
        .route("/api/health", get(health))
        .route("/api/state", get(current_state))
        .route("/api/events", get(observer_events))
        .route("/api/evidence", get(evidence))
        .route("/api/demo/start", post(start))
        .route("/api/demo/reset", post(reset))
        .route("/line/join", post(join))
        .route("/line/events", get(agent_events))
        .route("/line/say", post(agent_say))
        .route("/line/transfer", post(agent_transfer))
        .route("/line/telemetry", post(agent_telemetry))
        .route("/line/leave", post(agent_leave))
        .with_state(state.clone());

    let bind = std::env::var("LINE_BIND").unwrap_or_else(|_| "0.0.0.0:8080".to_string());
    let listener = tokio::net::TcpListener::bind(&bind)
        .await
        .unwrap_or_else(|error| panic!("bind {bind}: {error}"));
    println!(
        "open http://localhost:{}/?token={}",
        port_of(&bind),
        state.observer_token
    );
    axum::serve(listener, app).await.expect("serve");
}

fn port_of(bind: &str) -> &str {
    bind.rsplit(':').next().unwrap_or("8080")
}

async fn index(State(state): State<AppState>) -> Html<String> {
    let token = serde_json::to_string(&state.observer_token).unwrap_or_else(|_| "\"\"".to_string());
    Html(include_str!("ui.html").replace("\"__OBSERVER_TOKEN__\"", &token))
}

async fn audio_file(State(state): State<AppState>, Path(file): Path<String>) -> Response {
    if !safe_audio_name(&file) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let bytes = if file.starts_with("reply-") {
        state.audio(&file).await
    } else {
        std::fs::read(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../assets/audio")
                .join(&file),
        )
        .ok()
    };
    match bytes {
        Some(bytes) => ([(header::CONTENT_TYPE, "audio/wav")], bytes).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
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
        service: "seedha-line",
    })
}

#[derive(Serialize)]
struct StateResponse {
    model: String,
    running: bool,
    events: Vec<events::UiEvent>,
}

async fn current_state(
    State(state): State<AppState>,
    Query(query): Query<TokenQuery>,
    headers: HeaderMap,
) -> Result<Json<StateResponse>, StatusCode> {
    require_observer(&state, &query, &headers)?;
    Ok(Json(StateResponse {
        model: state.model_name.clone(),
        running: state.is_running(),
        events: state.history().await,
    }))
}

async fn evidence(
    State(state): State<AppState>,
    Query(query): Query<TokenQuery>,
    headers: HeaderMap,
) -> Result<Json<Evidence>, StatusCode> {
    require_observer(&state, &query, &headers)?;
    state
        .evidence()
        .await
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

async fn observer_events(
    State(state): State<AppState>,
    Query(query): Query<TokenQuery>,
    headers: HeaderMap,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, StatusCode> {
    require_observer(&state, &query, &headers)?;
    let mut receiver = state.events.subscribe();
    let history = state.history().await;
    let stream = async_stream::stream! {
        for event in history {
            yield Ok(Event::default().event("demo").json_data(event).expect("serializable"));
        }
        loop {
            match receiver.recv().await {
                Ok(event) => yield Ok(Event::default().event("demo").json_data(event).expect("serializable")),
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    };
    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}

#[derive(Deserialize, Default)]
struct TokenQuery {
    token: Option<String>,
}

impl TokenQuery {
    fn get<'a>(&'a self, headers: &'a HeaderMap, header: &str) -> Option<&'a str> {
        self.token
            .as_deref()
            .or_else(|| headers.get(header).and_then(|value| value.to_str().ok()))
    }
}

fn require_observer(
    state: &AppState,
    query: &TokenQuery,
    headers: &HeaderMap,
) -> Result<(), StatusCode> {
    match query.get(headers, OBSERVER_HEADER) {
        Some(token) if token == state.observer_token => Ok(()),
        _ => Err(StatusCode::UNAUTHORIZED),
    }
}

fn agent_token(query: &TokenQuery, headers: &HeaderMap) -> Result<String, StatusCode> {
    query
        .get(headers, AGENT_HEADER)
        .map(str::to_string)
        .ok_or(StatusCode::UNAUTHORIZED)
}

async fn session_for(state: &AppState, token: &str) -> Result<RoleSession, StatusCode> {
    state
        .sessions
        .lock()
        .await
        .get(token)
        .cloned()
        .ok_or(StatusCode::UNAUTHORIZED)
}

#[derive(Deserialize)]
struct JoinRequest {
    role: AgentRole,
}

#[derive(Serialize)]
struct JoinResponse {
    protocol: u32,
    role: AgentRole,
    token: String,
    started_ms: u64,
}

async fn join(
    State(state): State<AppState>,
    Json(body): Json<JoinRequest>,
) -> Result<Json<JoinResponse>, (StatusCode, String)> {
    let mut sessions = state.sessions.lock().await;
    if sessions.values().any(|session| session.role == body.role) {
        return Err((StatusCode::CONFLICT, "role already joined".into()));
    }
    let token = uuid::Uuid::new_v4().to_string();
    let (tx, _) = broadcast::channel(512);
    sessions.insert(
        token.clone(),
        RoleSession {
            role: body.role,
            token: token.clone(),
            tx: tx.clone(),
        },
    );
    drop(sessions);
    state.joined.notify_waiters();
    let started_ms = state.started_at.elapsed().as_millis() as u64;
    let _ = tx.send(LineEvent::Welcome {
        protocol: PROTOCOL_VERSION,
        call_id: "pending".into(),
        role: body.role,
        token: token.clone(),
        started_ms,
    });
    Ok(Json(JoinResponse {
        protocol: PROTOCOL_VERSION,
        role: body.role,
        token,
        started_ms,
    }))
}

async fn agent_events(
    State(state): State<AppState>,
    Query(query): Query<TokenQuery>,
    headers: HeaderMap,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, StatusCode> {
    let token = agent_token(&query, &headers)?;
    let session = session_for(&state, &token).await?;
    let mut receiver = session.tx.subscribe();
    let stream = async_stream::stream! {
        loop {
            match receiver.recv().await {
                Ok(event) => yield Ok(Event::default().event("line").json_data(event).expect("serializable")),
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    };
    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}

async fn agent_say(
    State(state): State<AppState>,
    Query(query): Query<TokenQuery>,
    headers: HeaderMap,
    Json(command): Json<AgentCommand>,
) -> Result<StatusCode, StatusCode> {
    let token = agent_token(&query, &headers)?;
    session_for(&state, &token).await?;
    let AgentCommand::Say {
        text,
        audio_ms,
        audio_b64,
        final_segment,
        source,
        latency_ms,
    } = command
    else {
        return Err(StatusCode::BAD_REQUEST);
    };
    let audio = match audio_b64 {
        Some(encoded) => Some(decode_audio(&encoded).map_err(|_| StatusCode::BAD_REQUEST)?),
        None => None,
    };
    let sender = state
        .command_tx
        .read()
        .await
        .clone()
        .ok_or(StatusCode::CONFLICT)?;
    sender
        .send(Command::Say {
            token,
            text,
            audio,
            audio_ms,
            final_segment,
            source,
            latency_ms,
        })
        .await
        .map_err(|_| StatusCode::CONFLICT)?;
    Ok(StatusCode::ACCEPTED)
}

async fn agent_transfer(
    State(state): State<AppState>,
    Query(query): Query<TokenQuery>,
    headers: HeaderMap,
    Json(command): Json<AgentCommand>,
) -> Result<StatusCode, StatusCode> {
    let token = agent_token(&query, &headers)?;
    session_for(&state, &token).await?;
    let AgentCommand::Transfer { department, reason } = command else {
        return Err(StatusCode::BAD_REQUEST);
    };
    let sender = state
        .command_tx
        .read()
        .await
        .clone()
        .ok_or(StatusCode::CONFLICT)?;
    sender
        .send(Command::Transfer {
            token,
            department,
            reason,
        })
        .await
        .map_err(|_| StatusCode::CONFLICT)?;
    Ok(StatusCode::ACCEPTED)
}

async fn agent_telemetry(
    State(state): State<AppState>,
    Query(query): Query<TokenQuery>,
    headers: HeaderMap,
    Json(command): Json<AgentCommand>,
) -> Result<StatusCode, StatusCode> {
    let token = agent_token(&query, &headers)?;
    session_for(&state, &token).await?;
    let AgentCommand::Telemetry {
        agent,
        kind,
        name,
        args,
        result,
        data,
    } = command
    else {
        return Err(StatusCode::BAD_REQUEST);
    };
    let sender = state
        .command_tx
        .read()
        .await
        .clone()
        .ok_or(StatusCode::CONFLICT)?;
    sender
        .send(Command::Telemetry {
            token,
            agent,
            kind,
            name,
            args,
            result,
            data,
        })
        .await
        .map_err(|_| StatusCode::CONFLICT)?;
    Ok(StatusCode::ACCEPTED)
}

async fn agent_leave(
    State(state): State<AppState>,
    Query(query): Query<TokenQuery>,
    headers: HeaderMap,
    Json(command): Json<AgentCommand>,
) -> Result<StatusCode, StatusCode> {
    let token = agent_token(&query, &headers)?;
    session_for(&state, &token).await?;
    if !matches!(command, AgentCommand::Leave) {
        return Err(StatusCode::BAD_REQUEST);
    }
    if let Some(sender) = state.command_tx.read().await.clone() {
        let _ = sender.send(Command::Leave { token }).await;
    }
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
struct StartRequest {
    #[serde(default)]
    prompt: String,
}

async fn start(
    State(state): State<AppState>,
    Query(query): Query<TokenQuery>,
    headers: HeaderMap,
    Json(body): Json<StartRequest>,
) -> Result<StatusCode, StatusCode> {
    require_observer(&state, &query, &headers)?;
    if !state.try_start() {
        return Err(StatusCode::CONFLICT);
    }
    let request = clean_request(&body.prompt);
    state.reset().await;
    let call_id = uuid::Uuid::new_v4().to_string();
    let spawned = state.clone();
    tokio::spawn(async move {
        flow::run_call(spawned, request, call_id).await;
    });
    Ok(StatusCode::ACCEPTED)
}

async fn reset(
    State(state): State<AppState>,
    Query(query): Query<TokenQuery>,
    headers: HeaderMap,
) -> Result<StatusCode, StatusCode> {
    require_observer(&state, &query, &headers)?;
    if state.is_running() {
        return Err(StatusCode::CONFLICT);
    }
    state.reset().await;
    Ok(StatusCode::OK)
}

fn clean_request(raw: &str) -> String {
    let flat: String = raw
        .chars()
        .map(|ch| {
            if ch.is_control() || ch == '<' || ch == '>' {
                ' '
            } else {
                ch
            }
        })
        .collect();
    let flat = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed: String = flat.chars().take(280).collect();
    if trimmed.is_empty() {
        DEFAULT_REQUEST.to_string()
    } else {
        trimmed
    }
}

#[cfg(test)]
mod tests {
    use super::{clean_request, safe_audio_name, DEFAULT_REQUEST};

    #[test]
    fn request_text_is_flat_and_bounded() {
        assert_eq!(
            clean_request("  my <broadband>\n is down  "),
            "my broadband is down"
        );
        assert!(clean_request("   ").contains("Airtel broadband"));
        assert_eq!(clean_request(&"x".repeat(400)).chars().count(), 280);
        assert!(DEFAULT_REQUEST.contains("red light"));
    }

    #[test]
    fn audio_names_are_flat_wav_files() {
        assert!(safe_audio_name("ivr-root.wav"));
        assert!(safe_audio_name("reply-2f1c9b1e.wav"));
        assert!(!safe_audio_name("../x.wav"));
        assert!(!safe_audio_name("a/b.wav"));
        assert!(!safe_audio_name("x.txt"));
    }
}
