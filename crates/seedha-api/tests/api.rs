use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Method, Request as HttpRequest, StatusCode};
use chrono::Utc;
use seedha_adapters::store::{
    CallLeg, EntryPointUpdate, NewCallEvent, NewRequest, Observation, Request, Store, StoreError,
};
use seedha_adapters::telephony::trace::Trace;
use seedha_api::{router, ApiConfig, AppState};
use seedha_core::{plan_for, ConsentRecord, EntryPoint, EscalationLevel, IssueKind, Outcome};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

const TRACE: &str = r#"
{"leg":"airtel:retention","at_ms":200,"kind":"answered"}
{"leg":"airtel:retention","at_ms":300,"kind":"prompt","text":"For billing press 1. For broadband plans press 2. For general care press 0.","options":[{"digit":"1","label":"billing"},{"digit":"2","label":"broadband plans"},{"digit":"0","label":"general care"}]}
{"leg":"airtel:retention","at_ms":1000,"kind":"hold"}
{"leg":"airtel:retention","at_ms":2000,"kind":"media","text":"Your call is important to us. Please continue to hold.","speech":0.9,"music":0.1}
{"leg":"airtel:retention","at_ms":5000,"kind":"media","text":"Hello, this is Priya. How can I help you?","speech":1.0,"music":0.0}
{"leg":"airtel:retention","at_ms":5200,"kind":"media","text":"Yes, speaking. How can I help?","speech":1.0,"music":0.0}
{"leg":"airtel:retention","at_ms":6000,"kind":"ended","reason":"completed"}
{"leg":"airtel:bb-tech","at_ms":200,"kind":"answered"}
{"leg":"airtel:bb-tech","at_ms":300,"kind":"prompt","text":"For billing press 1. For broadband plans press 2. For general care press 0.","options":[{"digit":"1","label":"billing"},{"digit":"2","label":"broadband plans"},{"digit":"0","label":"general care"}]}
{"leg":"airtel:bb-tech","at_ms":1000,"kind":"hold"}
{"leg":"airtel:bb-tech","at_ms":1500,"kind":"media","text":"All our agents are busy. Please stay on the line.","speech":0.9,"music":0.1}
{"leg":"airtel:bb-tech","at_ms":3000,"kind":"media","text":"Hello, this is Rahul. How can I help you?","speech":1.0,"music":0.0}
{"leg":"airtel:bb-tech","at_ms":3200,"kind":"media","text":"Yes, speaking. How can I help?","speech":1.0,"music":0.0}
{"leg":"airtel:bb-tech","at_ms":3300,"kind":"media","text":"Yes, this is Rahul from broadband technical. How can I help?","speech":1.0,"music":0.0}
{"leg":"airtel:bb-tech","at_ms":3400,"kind":"media","text":"Your complaint id is AIRTEL-4821. We will fix it by 2026-11-29.","speech":1.0,"music":0.0}
{"leg":"airtel:bb-tech","at_ms":3500,"kind":"ended","reason":"completed"}
{"leg":"airtel:care","at_ms":200,"kind":"answered"}
{"leg":"airtel:care","at_ms":300,"kind":"prompt","text":"For billing press 1. For broadband plans press 2. For general care press 0.","options":[{"digit":"1","label":"billing"},{"digit":"2","label":"broadband plans"},{"digit":"0","label":"general care"}]}
{"leg":"airtel:care","at_ms":1000,"kind":"hold"}
{"leg":"airtel:care","at_ms":2000,"kind":"media","text":"Your call is important to us. Please continue to hold.","speech":0.9,"music":0.1}
{"leg":"airtel:care","at_ms":20000,"kind":"ended","reason":"no_human"}
"#;

#[derive(Default)]
struct FakeState {
    requests: HashMap<Uuid, Request>,
    legs: HashMap<Uuid, Vec<CallLeg>>,
    outcomes: HashMap<Uuid, Outcome>,
    entry_points: Vec<EntryPoint>,
}

#[derive(Clone, Default)]
struct FakeStore {
    state: Arc<Mutex<FakeState>>,
}

impl FakeStore {
    fn with_entry_points(entry_points: Vec<EntryPoint>) -> Self {
        let store = Self::default();
        store
            .state
            .lock()
            .expect("fake store")
            .entry_points
            .extend(entry_points);
        store
    }

    fn request(&self, id: Uuid) -> Option<Request> {
        self.state
            .lock()
            .expect("fake store")
            .requests
            .get(&id)
            .cloned()
    }

    fn request_count(&self) -> usize {
        self.state.lock().expect("fake store").requests.len()
    }

    fn clear_outcome(&self, id: Uuid) {
        self.state.lock().expect("fake store").outcomes.remove(&id);
    }
}

#[async_trait]
impl Store for FakeStore {
    async fn create_request(&self, req: NewRequest) -> Result<Request, StoreError> {
        let request = Request {
            id: Uuid::new_v4(),
            user_phone: req.user_phone,
            company: req.company,
            issue_kind: req.issue_kind,
            account_ref: req.account_ref,
            ask: req.ask,
            consent: req.consent,
            stage: EscalationLevel::FrontLine,
            status: "created".into(),
            created_at: Utc::now(),
        };

        self.state
            .lock()
            .expect("fake store")
            .requests
            .insert(request.id, request.clone());

        Ok(request)
    }

    async fn plan(
        &self,
        company: &str,
        issue: IssueKind,
        stage: EscalationLevel,
        hour_ist: u8,
    ) -> Result<Vec<EntryPoint>, StoreError> {
        let state = self.state.lock().expect("fake store");
        Ok(plan_for(
            &state.entry_points,
            company,
            &issue,
            stage,
            hour_ist,
        ))
    }

    async fn create_leg(&self, leg: &CallLeg) -> Result<(), StoreError> {
        let mut state = self.state.lock().expect("fake store");
        let legs = state.legs.entry(leg.request_id).or_default();
        if !legs.iter().any(|stored| stored.id == leg.id) {
            legs.push(leg.clone());
        }
        Ok(())
    }

    async fn update_leg(&self, leg: &CallLeg) -> Result<(), StoreError> {
        let mut state = self.state.lock().expect("fake store");
        let legs = state.legs.entry(leg.request_id).or_default();
        let Some(stored) = legs.iter_mut().find(|stored| stored.id == leg.id) else {
            return Err(StoreError::NotFound(format!("leg {}", leg.id)));
        };
        *stored = leg.clone();
        Ok(())
    }

    async fn append_event(&self, _event: &NewCallEvent) -> Result<(), StoreError> {
        Ok(())
    }

    async fn save_outcome(&self, request_id: Uuid, outcome: &Outcome) -> Result<(), StoreError> {
        self.state
            .lock()
            .expect("fake store")
            .outcomes
            .insert(request_id, outcome.clone());
        Ok(())
    }

    async fn record_observation(&self, _obs: &Observation) -> Result<(), StoreError> {
        Ok(())
    }

    async fn get_request(&self, id: Uuid) -> Result<Option<Request>, StoreError> {
        Ok(self.request(id))
    }

    async fn list_legs(&self, request_id: Uuid) -> Result<Vec<CallLeg>, StoreError> {
        Ok(self
            .state
            .lock()
            .expect("fake store")
            .legs
            .get(&request_id)
            .cloned()
            .unwrap_or_default())
    }

    async fn get_outcome(&self, request_id: Uuid) -> Result<Option<Outcome>, StoreError> {
        Ok(self
            .state
            .lock()
            .expect("fake store")
            .outcomes
            .get(&request_id)
            .cloned())
    }

    async fn list_entry_points(
        &self,
        company: Option<&str>,
    ) -> Result<Vec<EntryPoint>, StoreError> {
        let mut entries: Vec<EntryPoint> = self
            .state
            .lock()
            .expect("fake store")
            .entry_points
            .iter()
            .filter(|entry| company.is_none_or(|company| entry.company == company))
            .cloned()
            .collect();
        entries.sort_by_key(|entry| (entry.expected_wait_s, entry.channel.clone()));
        Ok(entries)
    }

    async fn update_entry_point(
        &self,
        id: Uuid,
        update: &EntryPointUpdate,
    ) -> Result<EntryPoint, StoreError> {
        let mut state = self.state.lock().expect("fake store");
        let Some(entry) = state.entry_points.iter_mut().find(|entry| entry.id == id) else {
            return Err(StoreError::NotFound(format!("entry point {id}")));
        };
        entry.department = update.department.clone();
        entry.expected_wait_s = update.expected_wait_s;
        entry.active = update.active;
        entry.ask_template = update.ask_template.clone();
        Ok(entry.clone())
    }

    async fn set_request_status(&self, id: Uuid, status: &str) -> Result<(), StoreError> {
        let mut state = self.state.lock().expect("fake store");
        let Some(request) = state.requests.get_mut(&id) else {
            return Err(StoreError::NotFound(format!("request {id}")));
        };
        request.status = status.to_string();
        Ok(())
    }
}

fn entry(channel: &str, department: &str, expected_wait_s: u32) -> EntryPoint {
    EntryPoint {
        id: Uuid::new_v4(),
        company: "Airtel".into(),
        issue_kind: IssueKind::BroadbandOutage,
        channel: channel.into(),
        department: department.into(),
        level: EscalationLevel::FrontLine,
        expected_wait_s,
        opens_at: 0,
        closes_at: 24,
        ask_template: "a line test and a credit note".into(),
        active: true,
    }
}

fn airtel_entries() -> Vec<EntryPoint> {
    vec![
        entry("airtel:retention", "retention", 180),
        entry("airtel:bb-tech", "broadband technical", 420),
        entry("airtel:care", "general care", 900),
    ]
}

fn app(store: FakeStore, mock_speed: f64) -> axum::Router {
    let trace = Trace::parse("test", TRACE).expect("valid test trace");
    let state = AppState::new(Arc::new(store), ApiConfig { trace, mock_speed });
    router(state)
}

fn request_body(consent: Option<bool>) -> Value {
    json!({
        "user_phone": "+919812345678",
        "company": "Airtel",
        "issue_kind": "broadband_outage",
        "account_ref": "AIR-778812",
        "ask": "a line test and a credit note",
        "consent": consent,
    })
}

async fn call(
    app: &axum::Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    call_with_headers(app, method, uri, body, &[]).await
}

async fn call_with_headers(
    app: &axum::Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
    extra_headers: &[(&str, &str)],
) -> (StatusCode, Value) {
    let mut builder = HttpRequest::builder().method(method).uri(uri);
    for (name, value) in extra_headers {
        builder = builder.header(*name, *value);
    }

    let request = match body {
        Some(body) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .expect("request"),
        None => builder.body(Body::empty()).expect("request"),
    };

    let response = app.clone().oneshot(request).await.expect("response");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body");
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };

    (status, value)
}

async fn wait_for_terminal(app: &axum::Router, id: &str) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);

    loop {
        let (_, body) = call(app, Method::GET, &format!("/api/requests/{id}"), None).await;
        let status = body["request"]["status"].as_str().unwrap_or_default();
        if matches!(
            status,
            "human_reached" | "bridged" | "ended" | "cancelled" | "no_plan"
        ) {
            return body;
        }

        assert!(
            tokio::time::Instant::now() < deadline,
            "the request never finished: {body}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn sse_events(body: &str) -> Vec<Value> {
    body.lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(|data| serde_json::from_str(data.trim_start()).expect("sse data is json"))
        .collect()
}

#[tokio::test]
async fn health_reports_the_service() {
    let app = app(FakeStore::with_entry_points(airtel_entries()), 100.0);

    let (status, body) = call(&app, Method::GET, "/api/health", None).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");
    assert_eq!(body["service"], "seedha-api");
    assert_eq!(body["build"], "dev");
}

#[tokio::test]
async fn the_root_page_serves_the_live_view() {
    let app = app(FakeStore::with_entry_points(airtel_entries()), 100.0);

    let (status, body) = call(&app, Method::GET, "/", None).await;

    assert_eq!(status, StatusCode::OK);
    let html = body.as_str().expect("html");
    for field in [
        "user_phone",
        "company",
        "issue_kind",
        "account_ref",
        "ask",
        "consent",
    ] {
        assert!(
            html.contains(&format!("name=\"{field}\"")),
            "the request form is missing {field}"
        );
    }
    assert!(html.contains(r#"/api/requests/${encodeURIComponent(requestId)}/events"#));
    assert!(html.contains("id=\"graph-view\""));
    assert!(html.contains("Graph admin"));
}

#[tokio::test]
async fn a_request_without_consent_is_refused() {
    let store = FakeStore::with_entry_points(airtel_entries());
    let app = app(store.clone(), 100.0);

    let (status, body) = call(
        &app,
        Method::POST,
        "/api/requests",
        Some(request_body(Some(false))),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "consent_declined");

    let mut missing = request_body(None);
    missing.as_object_mut().expect("object").remove("consent");
    let (status, body) = call(&app, Method::POST, "/api/requests", Some(missing)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "consent_required");

    assert_eq!(store.request_count(), 0);
}

#[tokio::test]
async fn a_request_returns_a_plan_and_a_live_runtime() {
    let store = FakeStore::with_entry_points(airtel_entries());
    let app = app(store.clone(), 100.0);

    let (status, body) = call(
        &app,
        Method::POST,
        "/api/requests",
        Some(request_body(Some(true))),
    )
    .await;

    assert_eq!(status, StatusCode::CREATED);
    let id = Uuid::parse_str(body["request_id"].as_str().expect("request id"))
        .expect("valid request id");

    let channels: Vec<&str> = body["plan"]["entries"]
        .as_array()
        .expect("plan entries")
        .iter()
        .map(|entry| entry["channel"].as_str().expect("channel"))
        .collect();
    assert_eq!(
        channels,
        vec!["airtel:retention", "airtel:bb-tech", "airtel:care"]
    );

    let legs = body["legs"].as_array().expect("legs");
    assert_eq!(legs.len(), 3);
    assert_eq!(legs[0]["state"], "queued");
    assert_eq!(legs[1]["department"], "broadband technical");

    let stored = store.request(id).expect("the request is stored");
    assert_eq!(stored.status, "running");
    assert!(matches!(
        stored.consent,
        ConsentRecord::Granted {
            recording: false,
            ..
        }
    ));

    let (status, body) = call(&app, Method::GET, &format!("/api/requests/{id}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["request"]["id"], id.to_string());
    assert_eq!(body["plan"]["entries"].as_array().expect("plan").len(), 3);
    assert_eq!(body["legs"].as_array().expect("legs").len(), 3);
    assert_eq!(body["outcome"], Value::Null);
}

#[tokio::test]
async fn cancel_stops_every_leg() {
    let store = FakeStore::with_entry_points(airtel_entries());
    let app = app(store.clone(), 1.0);

    let (status, body) = call(
        &app,
        Method::POST,
        "/api/requests",
        Some(request_body(Some(true))),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = body["request_id"].as_str().expect("request id").to_string();

    let (status, body) = call(
        &app,
        Method::POST,
        &format!("/api/requests/{id}/cancel"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "cancelling");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    let body = loop {
        let (_, body) = call(&app, Method::GET, &format!("/api/requests/{id}"), None).await;
        if body["request"]["status"] == "cancelled" {
            break body;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the request never reached cancelled: {body}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    };

    let legs = body["legs"].as_array().expect("legs");
    assert_eq!(legs.len(), 3);
    for leg in legs {
        assert_eq!(leg["state"], "ended");
        assert_eq!(leg["end_reason"], "cancelled");
    }
}

#[tokio::test]
async fn the_event_stream_is_ordered_and_resumes() {
    let store = FakeStore::with_entry_points(airtel_entries());
    let app = app(store.clone(), 100.0);

    let (status, created) = call(
        &app,
        Method::POST,
        "/api/requests",
        Some(request_body(Some(true))),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = created["request_id"]
        .as_str()
        .expect("request id")
        .to_string();

    let finished = wait_for_terminal(&app, &id).await;
    assert_eq!(finished["request"]["status"], "bridged");

    let legs = finished["legs"].as_array().expect("legs");
    let winner = legs
        .iter()
        .find(|leg| leg["channel"] == "airtel:bb-tech")
        .expect("the technical leg");
    assert_eq!(winner["department"], "broadband technical");
    assert_eq!(winner["state"], "bridged");
    assert_eq!(winner["verified"], true);
    assert!(winner["human_at"].is_string());
    for leg in legs.iter().filter(|leg| leg["channel"] != "airtel:bb-tech") {
        assert_eq!(leg["state"], "ended");
        assert_eq!(leg["end_reason"], "cancelled");
    }

    assert_eq!(finished["outcome"]["complaint_id"], "AIRTEL-4821");
    assert_eq!(finished["outcome"]["promised_at"], "2026-11-29");
    assert_eq!(
        finished["brief"],
        "Airtel broadband outage. Broadband technical. Ask for a line test and a credit note."
    );

    store.clear_outcome(Uuid::parse_str(&id).expect("the request id"));
    let (status, view) = call(&app, Method::GET, &format!("/api/requests/{id}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        view["outcome"]["complaint_id"], "AIRTEL-4821",
        "the request view must fall back to the runtime outcome"
    );
    assert_eq!(
        view["brief"],
        "Airtel broadband outage. Broadband technical. Ask for a line test and a credit note."
    );

    let (status, body) = call(
        &app,
        Method::GET,
        &format!("/api/requests/{id}/events"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let events = sse_events(body.as_str().expect("an sse body"));
    assert!(events.len() >= 8, "expected a leg timeline, got {events:?}");

    let seqs: Vec<u64> = events
        .iter()
        .map(|event| event["seq"].as_u64().expect("seq"))
        .collect();
    let expected: Vec<u64> = (1..=events.len() as u64).collect();
    assert_eq!(seqs, expected);

    let kinds: Vec<&str> = events
        .iter()
        .map(|event| event["kind"].as_str().expect("kind"))
        .collect();
    for kind in [
        "answered",
        "prompt",
        "decision",
        "action",
        "hold",
        "human_detected",
        "verified",
        "brief",
        "bridged",
        "outcome",
        "ended",
    ] {
        assert!(kinds.contains(&kind), "missing {kind} in {kinds:?}");
    }

    let brief = events
        .iter()
        .find(|event| event["kind"] == "brief")
        .expect("a brief event");
    assert_eq!(
        brief["data"]["text"],
        "Airtel broadband outage. Broadband technical. Ask for a line test and a credit note."
    );

    let outcome = events
        .iter()
        .find(|event| event["kind"] == "outcome")
        .expect("an outcome event");
    assert_eq!(outcome["data"]["outcome"]["complaint_id"], "AIRTEL-4821");
    assert_eq!(outcome["data"]["outcome"]["promised_at"], "2026-11-29");

    let human = kinds
        .iter()
        .position(|kind| *kind == "human_detected")
        .expect("a human event");
    let ended = kinds
        .iter()
        .position(|kind| *kind == "ended")
        .expect("an ended event");
    assert!(
        human < ended,
        "the winner must be detected before the losers end"
    );

    for event in &events {
        assert_eq!(event["request_id"], id);
        assert!(Uuid::parse_str(event["leg_id"].as_str().expect("leg id")).is_ok());
        assert!(event["data"].is_object());
        assert!(chrono::DateTime::parse_from_rfc3339(event["at"].as_str().expect("at")).is_ok());
    }

    let resume_from = seqs[0];
    let resume_header = resume_from.to_string();
    let (status, body) = call_with_headers(
        &app,
        Method::GET,
        &format!("/api/requests/{id}/events"),
        None,
        &[("last-event-id", resume_header.as_str())],
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let resumed = sse_events(body.as_str().expect("an sse body"));
    assert!(!resumed.is_empty(), "resume must replay the tail");
    assert!(resumed
        .iter()
        .all(|event| event["seq"].as_u64().expect("seq") > resume_from));
    assert_eq!(resumed[0]["seq"].as_u64(), Some(resume_from + 1));
}

#[tokio::test]
async fn the_event_stream_404s_for_an_unknown_request() {
    let app = app(FakeStore::with_entry_points(airtel_entries()), 100.0);

    let (status, _) = call(
        &app,
        Method::GET,
        &format!("/api/requests/{}/events", Uuid::new_v4()),
        None,
    )
    .await;

    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_graph_lists_filters_and_reorders_the_plan() {
    let app = app(FakeStore::with_entry_points(airtel_entries()), 100.0);

    let (status, body) = call(&app, Method::GET, "/api/graph", None).await;
    assert_eq!(status, StatusCode::OK);
    let entries = body["entry_points"].as_array().expect("entry points");
    let channels: Vec<&str> = entries
        .iter()
        .map(|entry| entry["channel"].as_str().expect("channel"))
        .collect();
    assert_eq!(
        channels,
        vec!["airtel:retention", "airtel:bb-tech", "airtel:care"]
    );

    let (status, body) = call(&app, Method::GET, "/api/graph?company=Airtel", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["entry_points"].as_array().expect("entries").len(), 3);

    let (_, body) = call(&app, Method::GET, "/api/graph?company=Unknown", None).await;
    assert_eq!(body["entry_points"].as_array().expect("entries").len(), 0);

    let bb_tech = entries
        .iter()
        .find(|entry| entry["channel"] == "airtel:bb-tech")
        .expect("the broadband technical entry");
    let id = bb_tech["id"].as_str().expect("entry id");

    let (status, body) = call(
        &app,
        Method::PUT,
        &format!("/api/graph/entry-points/{id}"),
        Some(json!({
            "department": "broadband escalations",
            "expected_wait_s": 60,
            "active": true,
            "ask_template": "a written resolution date",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["department"], "broadband escalations");
    assert_eq!(body["expected_wait_s"], 60);

    let (_, body) = call(&app, Method::GET, "/api/graph", None).await;
    let first = &body["entry_points"][0];
    assert_eq!(first["id"], id);
    assert_eq!(first["department"], "broadband escalations");

    let (status, created) = call(
        &app,
        Method::POST,
        "/api/requests",
        Some(request_body(Some(true))),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let plan = created["plan"]["entries"].as_array().expect("plan");
    assert_eq!(plan[0]["channel"], "airtel:bb-tech");
    assert_eq!(plan[0]["expected_wait_s"], 60);
}

#[tokio::test]
async fn the_graph_rejects_an_unknown_entry_point_and_an_empty_department() {
    let app = app(FakeStore::with_entry_points(airtel_entries()), 100.0);
    let update = json!({
        "department": "broadband escalations",
        "expected_wait_s": 60,
        "active": true,
        "ask_template": "a written resolution date",
    });

    let (status, _) = call(
        &app,
        Method::PUT,
        &format!("/api/graph/entry-points/{}", Uuid::new_v4()),
        Some(update),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (_, body) = call(&app, Method::GET, "/api/graph", None).await;
    let id = body["entry_points"][0]["id"]
        .as_str()
        .expect("entry id")
        .to_string();
    let (status, _) = call(
        &app,
        Method::PUT,
        &format!("/api/graph/entry-points/{id}"),
        Some(json!({
            "department": "  ",
            "expected_wait_s": 60,
            "active": true,
            "ask_template": "a written resolution date",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
