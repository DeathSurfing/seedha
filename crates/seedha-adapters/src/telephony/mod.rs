use async_trait::async_trait;
use seedha_core::EntryPoint;
use uuid::Uuid;

#[async_trait]
pub trait Telephony: Send + Sync {
    async fn dial(&self, request_id: Uuid, entry: &EntryPoint) -> Result<String, TelephonyError>;
    async fn press(&self, handle: &str, digit: char) -> Result<(), TelephonyError>;
    async fn hangup(&self, handle: &str) -> Result<(), TelephonyError>;
}

#[derive(Debug, thiserror::Error)]
pub enum TelephonyError {
    #[error("telephony error: {0}")]
    Message(String),
}
