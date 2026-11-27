use async_trait::async_trait;

use crate::telephony::{AudioChunk, AudioClip};

use super::{Speech, SpeechError, Transcript, Voice};

const SAMPLE_RATE: u32 = 8_000;

#[derive(Debug, Clone)]
pub struct MockSpeech {
    confidence: f32,
}

impl Default for MockSpeech {
    fn default() -> Self {
        Self::new()
    }
}

impl MockSpeech {
    pub fn new() -> Self {
        Self { confidence: 1.0 }
    }

    pub fn with_confidence(confidence: f32) -> Self {
        Self { confidence }
    }
}

#[async_trait]
impl Speech for MockSpeech {
    async fn transcribe(&self, chunk: AudioChunk) -> Result<Transcript, SpeechError> {
        let text = String::from_utf8(chunk.bytes).map_err(|_| SpeechError::InvalidUtf8)?;

        Ok(Transcript {
            text,
            confidence: self.confidence,
        })
    }

    async fn synthesize(&self, text: &str, _voice: Voice) -> Result<AudioClip, SpeechError> {
        Ok(AudioClip {
            bytes: text.as_bytes().to_vec(),
            sample_rate: SAMPLE_RATE,
        })
    }
}
