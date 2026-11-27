use async_trait::async_trait;

#[async_trait]
pub trait Speech: Send + Sync {
    async fn transcribe(&self, audio: &[u8], sample_rate: u32) -> Result<String, SpeechError>;
    async fn synthesize(&self, text: &str, voice: &str) -> Result<Vec<u8>, SpeechError>;
}

#[derive(Debug, thiserror::Error)]
pub enum SpeechError {
    #[error("speech error: {0}")]
    Message(String),
}
