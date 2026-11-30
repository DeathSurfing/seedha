use std::sync::Arc;

use seedha_adapters::store::PostgresStore;
use seedha_adapters::telephony::trace::Trace;
use seedha_api::{router, ApiConfig, AppState};

const DEFAULT_TRACE: &str = include_str!("../../../tests/traces/airtel-broadband-01.jsonl");

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let database_url = std::env::var("DATABASE_URL").expect("DATABASE_URL must be set");
    let store = PostgresStore::connect(&database_url)
        .await
        .expect("connect to postgres");

    let role = std::env::var("ROLE").unwrap_or_else(|_| "all".into());
    if role != "all" {
        tracing::warn!(%role, "phase 4a serves every role from one process");
    }

    let telephony = std::env::var("TELEPHONY").unwrap_or_else(|_| "mock".into());
    if telephony != "mock" {
        tracing::warn!(%telephony, "only the mock telephony adapter is wired in phase 4a");
    }

    let trace_text = match std::env::var("SEEDHA_TRACE") {
        Ok(path) => std::fs::read_to_string(&path).expect("read the seedha trace"),
        Err(_) => DEFAULT_TRACE.to_string(),
    };
    let trace = Trace::parse("airtel-broadband-01", &trace_text).expect("parse the seedha trace");
    // The shared trace names its legs a, b, and c. Pin them to the seeded
    // Airtel channels so the broadband technical leg is the one that reaches a
    // human first, and no dial-order race decides the winner.
    let trace = trace.rename_legs(&["airtel:retention", "airtel:bb-tech", "airtel:care"]);

    let mock_speed = std::env::var("MOCK_SPEED")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(1.0);

    let state = AppState::new(Arc::new(store), ApiConfig { trace, mock_speed });

    let app = router(state);
    let listener = tokio::net::TcpListener::bind("0.0.0.0:8080")
        .await
        .expect("bind 8080");

    println!(
        "seedha-api listening on http://0.0.0.0:8080 (role: {role}, telephony: {telephony}, speed: {mock_speed})"
    );

    axum::serve(listener, app).await.expect("serve");
}
