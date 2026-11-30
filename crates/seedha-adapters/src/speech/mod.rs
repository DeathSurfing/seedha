use async_trait::async_trait;

use crate::telephony::{AudioChunk, AudioClip};

pub mod mock;
pub mod sarvam;

#[derive(Debug, Clone, PartialEq)]
pub struct Transcript {
    pub text: String,
    pub confidence: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Voice {
    pub name: String,
    pub language: String,
}

impl Voice {
    pub fn new(name: impl Into<String>, language: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            language: language.into(),
        }
    }
}

impl Default for Voice {
    fn default() -> Self {
        Self::new("anushka", "hi-IN")
    }
}

#[async_trait]
pub trait Speech: Send + Sync {
    async fn transcribe(&self, chunk: AudioChunk) -> Result<Transcript, SpeechError>;
    async fn synthesize(&self, text: &str, voice: Voice) -> Result<AudioClip, SpeechError>;
}

#[derive(Debug, thiserror::Error)]
pub enum SpeechError {
    #[error("speech: the audio payload is not utf-8")]
    InvalidUtf8,
    #[error("speech: {0}")]
    Message(String),
}
