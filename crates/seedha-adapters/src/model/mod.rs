use async_trait::async_trait;
use seedha_core::{CallBelief, Decision, Menu};

#[async_trait]
pub trait ModelClient: Send + Sync {
    async fn decide(
        &self,
        belief: &CallBelief,
        menu: Option<&Menu>,
    ) -> Result<Decision, ModelError>;
}

#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    #[error("model error: {0}")]
    Message(String),
}
