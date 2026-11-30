use async_trait::async_trait;
use chrono::{DateTime, Utc};
use seedha_core::{ConsentRecord, EntryPoint, EscalationLevel, IssueKind, LegState, Outcome};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

pub mod postgres;

pub use postgres::PostgresStore;

#[async_trait]
pub trait Store: Send + Sync {
    async fn create_request(&self, req: NewRequest) -> Result<Request, StoreError>;

    async fn plan(
        &self,
        company: &str,
        issue: IssueKind,
        stage: EscalationLevel,
        hour_ist: u8,
    ) -> Result<Vec<EntryPoint>, StoreError>;

    async fn create_leg(&self, leg: &CallLeg) -> Result<(), StoreError>;

    async fn update_leg(&self, leg: &CallLeg) -> Result<(), StoreError>;

    async fn append_event(&self, event: &NewCallEvent) -> Result<(), StoreError>;

    async fn save_outcome(&self, request_id: Uuid, outcome: &Outcome) -> Result<(), StoreError>;

    async fn record_observation(&self, obs: &Observation) -> Result<(), StoreError>;

    async fn get_request(&self, id: Uuid) -> Result<Option<Request>, StoreError>;

    async fn list_legs(&self, request_id: Uuid) -> Result<Vec<CallLeg>, StoreError>;

    async fn get_outcome(&self, request_id: Uuid) -> Result<Option<Outcome>, StoreError>;

    async fn list_entry_points(&self, company: Option<&str>)
        -> Result<Vec<EntryPoint>, StoreError>;

    async fn update_entry_point(
        &self,
        id: Uuid,
        update: &EntryPointUpdate,
    ) -> Result<EntryPoint, StoreError>;

    async fn set_request_status(&self, id: Uuid, status: &str) -> Result<(), StoreError>;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewRequest {
    pub user_phone: String,
    pub company: String,
    pub issue_kind: IssueKind,
    pub account_ref: Option<String>,
    pub ask: String,
    pub consent: ConsentRecord,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: Uuid,
    pub user_phone: String,
    pub company: String,
    pub issue_kind: IssueKind,
    pub account_ref: Option<String>,
    pub ask: String,
    pub consent: ConsentRecord,
    pub stage: EscalationLevel,
    pub status: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallLeg {
    pub id: Uuid,
    pub request_id: Uuid,
    pub entry_point_id: Uuid,
    pub state: LegState,
    pub started_at: DateTime<Utc>,
    pub human_at: Option<DateTime<Utc>>,
    pub ended_at: Option<DateTime<Utc>>,
    pub end_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewCallEvent {
    pub leg_id: Uuid,
    pub at: DateTime<Utc>,
    pub kind: String,
    pub payload: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryPointUpdate {
    pub department: String,
    pub expected_wait_s: u32,
    pub active: bool,
    pub ask_template: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Observation {
    pub entry_point_id: Uuid,
    pub observed_at: DateTime<Utc>,
    pub wait_s: u32,
    pub reached_human: bool,
    pub right_department: bool,
    pub resolved: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("store error: {0}")]
    Message(String),
    #[error("not found: {0}")]
    NotFound(String),
}
