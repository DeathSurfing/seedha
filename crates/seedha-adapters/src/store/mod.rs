use async_trait::async_trait;
use seedha_core::{CallBelief, EntryPoint, RoutePlan};
use uuid::Uuid;

#[async_trait]
pub trait Store: Send + Sync {
    async fn plan(
        &self,
        request_id: Uuid,
        company: &str,
        issue: &str,
        stage: u8,
        hour_ist: u8,
    ) -> Result<RoutePlan, StoreError>;

    async fn save_belief(&self, belief: &CallBelief) -> Result<(), StoreError>;

    async fn record_entry(&self, entry: &EntryPoint) -> Result<(), StoreError>;
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("store error: {0}")]
    Message(String),
}
