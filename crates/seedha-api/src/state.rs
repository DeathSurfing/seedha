use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use chrono::{DateTime, Utc};
use seedha_adapters::model::ModelClient;
use seedha_adapters::speech::{mock::MockSpeech, Speech};
use seedha_adapters::store::{CallLeg, Store};
use seedha_adapters::telephony::mock::MockTelephony;
use seedha_adapters::telephony::trace::Trace;
use seedha_core::{ConsentRecord, EntryPoint, LegState, Outcome};
use seedha_worker::supervisor::{supervise, CallContext, LegSpec};
use seedha_worker::writer::{CallEventKind, CallEventRecord};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::events::EventBus;
use crate::model::ScriptedModel;

pub const MAX_RUNNING_LEGS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestStatus {
    Queued,
    Running,
    HumanReached,
    Bridged,
    Ended,
    Cancelled,
    NoPlan,
}

impl RequestStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::HumanReached => "human_reached",
            Self::Bridged => "bridged",
            Self::Ended => "ended",
            Self::Cancelled => "cancelled",
            Self::NoPlan => "no_plan",
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::HumanReached | Self::Bridged | Self::Ended | Self::Cancelled | Self::NoPlan
        )
    }
}

pub struct ApiConfig {
    pub trace: Trace,
    pub mock_speed: f64,
}

#[derive(Clone)]
pub struct AppState {
    pub store: Arc<dyn Store>,
    pub bus: EventBus,
    pub runtimes: RuntimeRegistry,
    pub trace: Arc<Trace>,
    pub speech: Arc<dyn Speech>,
    pub model: Arc<dyn ModelClient>,
    pub mock_speed: f64,
    pub started_at: DateTime<Utc>,
}

impl AppState {
    pub fn new(store: Arc<dyn Store>, config: ApiConfig) -> Self {
        Self {
            store,
            bus: EventBus::default(),
            runtimes: RuntimeRegistry::default(),
            trace: Arc::new(config.trace),
            speech: Arc::new(MockSpeech::new()),
            model: Arc::new(ScriptedModel),
            mock_speed: config.mock_speed,
            started_at: Utc::now(),
        }
    }
}

#[derive(Clone, Default)]
pub struct RuntimeRegistry {
    inner: Arc<RwLock<HashMap<Uuid, Arc<RequestRuntime>>>>,
}

impl RuntimeRegistry {
    pub fn insert(&self, runtime: Arc<RequestRuntime>) {
        self.inner
            .write()
            .expect("runtime registry")
            .insert(runtime.request_id, runtime);
    }

    pub fn get(&self, request_id: Uuid) -> Option<Arc<RequestRuntime>> {
        self.inner
            .read()
            .expect("runtime registry")
            .get(&request_id)
            .cloned()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct LegView {
    pub leg_id: Uuid,
    pub entry_point_id: Uuid,
    pub channel: Option<String>,
    pub department: Option<String>,
    pub state: LegState,
    pub verified: bool,
    pub started_at: Option<DateTime<Utc>>,
    pub human_at: Option<DateTime<Utc>>,
    pub ended_at: Option<DateTime<Utc>>,
    pub end_reason: Option<String>,
}

impl From<&CallLeg> for LegView {
    fn from(leg: &CallLeg) -> Self {
        Self {
            leg_id: leg.id,
            entry_point_id: leg.entry_point_id,
            channel: None,
            department: None,
            state: leg.state,
            verified: false,
            started_at: Some(leg.started_at),
            human_at: leg.human_at,
            ended_at: leg.ended_at,
            end_reason: leg.end_reason.clone(),
        }
    }
}

pub struct RequestRuntime {
    pub request_id: Uuid,
    pub plan: Vec<EntryPoint>,
    pub cancel: CancellationToken,
    legs: Mutex<Vec<LegView>>,
    status: Mutex<RequestStatus>,
    brief: Mutex<Option<String>>,
    outcome: Mutex<Option<Outcome>>,
}

impl RequestRuntime {
    pub fn new(request_id: Uuid, plan: Vec<EntryPoint>, legs: &[LegSpec]) -> Self {
        let legs = legs
            .iter()
            .map(|leg| LegView {
                leg_id: leg.leg_id,
                entry_point_id: leg.entry.id,
                channel: Some(leg.entry.channel.clone()),
                department: Some(leg.entry.department.clone()),
                state: LegState::Queued,
                verified: false,
                started_at: None,
                human_at: None,
                ended_at: None,
                end_reason: None,
            })
            .collect();

        Self {
            request_id,
            plan,
            cancel: CancellationToken::new(),
            legs: Mutex::new(legs),
            status: Mutex::new(RequestStatus::Queued),
            brief: Mutex::new(None),
            outcome: Mutex::new(None),
        }
    }

    pub fn legs(&self) -> Vec<LegView> {
        self.legs.lock().expect("runtime legs").clone()
    }

    pub fn brief(&self) -> Option<String> {
        self.brief.lock().expect("runtime brief").clone()
    }

    pub fn outcome(&self) -> Option<Outcome> {
        self.outcome.lock().expect("runtime outcome").clone()
    }

    pub fn status(&self) -> RequestStatus {
        *self.status.lock().expect("runtime status")
    }

    pub fn set_status(&self, status: RequestStatus) {
        *self.status.lock().expect("runtime status") = status;
    }

    pub fn is_terminal(&self) -> bool {
        self.status().is_terminal()
    }

    pub fn apply(&self, record: &CallEventRecord) {
        {
            let mut legs = self.legs.lock().expect("runtime legs");
            if let Some(leg) = legs.iter_mut().find(|leg| leg.leg_id == record.leg_id) {
                if let Some(state) = record
                    .payload
                    .get("state")
                    .and_then(|value| serde_json::from_value::<LegState>(value.clone()).ok())
                {
                    leg.state = state;
                }

                match record.kind {
                    CallEventKind::Answered => leg.started_at = Some(record.at),
                    CallEventKind::HumanDetected => leg.human_at = Some(record.at),
                    CallEventKind::Verified => {
                        leg.verified = record
                            .payload
                            .get("ok")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                    }
                    CallEventKind::Ended => {
                        leg.state = LegState::Ended;
                        leg.ended_at = Some(record.at);
                        leg.end_reason = record
                            .payload
                            .get("reason")
                            .and_then(Value::as_str)
                            .map(str::to_string);
                    }
                    _ => {}
                }
            }
        }

        if record.kind == CallEventKind::Brief {
            if let Some(text) = record.payload.get("text").and_then(Value::as_str) {
                *self.brief.lock().expect("runtime brief") = Some(text.to_string());
            }
        }

        if record.kind == CallEventKind::Outcome {
            if let Some(value) = record.payload.get("outcome") {
                if let Ok(outcome) = serde_json::from_value::<Outcome>(value.clone()) {
                    *self.outcome.lock().expect("runtime outcome") = Some(outcome);
                }
            }
        }
    }
}

pub async fn run_request(
    state: AppState,
    runtime: Arc<RequestRuntime>,
    legs: Vec<LegSpec>,
    user_phone: String,
    consent: ConsentRecord,
) {
    let request_id = runtime.request_id;
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let bus = state.bus.clone();
    let runtime_for_pump = runtime.clone();

    let pump = tokio::spawn(async move {
        while let Some(record) = receiver.recv().await {
            runtime_for_pump.apply(&record);
            bus.publish(record);
        }
    });

    let telephony = Arc::new(MockTelephony::with_speed(
        (*state.trace).clone(),
        state.mock_speed,
    ));

    let result = supervise(
        CallContext {
            request_id,
            user_phone,
            consent: Some(consent),
        },
        legs,
        telephony,
        state.speech.clone(),
        state.model.clone(),
        runtime.cancel.clone(),
        Some(sender),
    )
    .await;

    if let Err(error) = pump.await {
        tracing::error!(error = %error, "the event pump task failed");
    }

    if let Some(outcome) = result.outcome() {
        if let Err(error) = state.store.save_outcome(request_id, outcome).await {
            tracing::error!(
                request = %request_id,
                error = %error,
                "failed to persist the outcome"
            );
        }
    }

    let status = if result.bridged() {
        RequestStatus::Bridged
    } else if runtime.cancel.is_cancelled() {
        RequestStatus::Cancelled
    } else {
        RequestStatus::Ended
    };

    runtime.set_status(status);
    state.bus.close(request_id);

    if let Err(error) = state
        .store
        .set_request_status(request_id, status.as_str())
        .await
    {
        tracing::error!(
            request = %request_id,
            error = %error,
            "failed to persist the request status"
        );
    }
}
