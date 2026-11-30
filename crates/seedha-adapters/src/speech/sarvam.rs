use std::sync::Arc;

use async_trait::async_trait;
use base64::Engine;
use serde::{Deserialize, Serialize};

use crate::telephony::{AudioChunk, AudioClip};

use super::{Speech, SpeechError, Transcript, Voice};

pub const TRANSCRIBE_MODEL: &str = "saaras:v4";
pub const TRANSCRIBE_MODE: &str = "codemix";
pub const SYNTHESIS_MODEL: &str = "bulbul:v2";
pub const OUTPUT_SAMPLE_RATE: u32 = 8_000;

pub struct SarvamConfig {
    pub api_key: String,
    pub base_url: String,
    pub default_speaker: String,
}

impl SarvamConfig {
    pub fn new(
        api_key: impl Into<String>,
        base_url: impl Into<String>,
        default_speaker: impl Into<String>,
    ) -> Self {
        Self {
            api_key: api_key.into(),
            base_url: base_url.into(),
            default_speaker: default_speaker.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscribeRequest {
    pub audio: Vec<u8>,
    pub model: String,
    pub mode: String,
    pub language: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SynthesizeRequest {
    pub text: String,
    pub speaker: String,
    pub language: String,
}

#[async_trait]
pub trait SarvamHttp: Send + Sync {
    async fn transcribe(&self, request: TranscribeRequest) -> Result<String, SpeechError>;
    async fn synthesize(&self, request: SynthesizeRequest) -> Result<String, SpeechError>;
}

pub struct SarvamSpeech {
    http: Arc<dyn SarvamHttp>,
    default_speaker: String,
}

impl SarvamSpeech {
    pub fn new(config: SarvamConfig) -> Self {
        let SarvamConfig {
            api_key,
            base_url,
            default_speaker,
        } = config;
        let http = ReqwestSarvamHttp::new(api_key, base_url);

        Self {
            http: Arc::new(http),
            default_speaker,
        }
    }

    pub fn with_http(config: SarvamConfig, http: Arc<dyn SarvamHttp>) -> Self {
        Self {
            http,
            default_speaker: config.default_speaker,
        }
    }
}

#[async_trait]
impl Speech for SarvamSpeech {
    async fn transcribe(&self, chunk: AudioChunk) -> Result<Transcript, SpeechError> {
        let body = self
            .http
            .transcribe(TranscribeRequest {
                audio: chunk.wav_bytes(),
                model: TRANSCRIBE_MODEL.into(),
                mode: TRANSCRIBE_MODE.into(),
                language: None,
            })
            .await?;

        let response: TranscribeResponse = serde_json::from_str(&body)
            .map_err(|err| SpeechError::Message(format!("sarvam: invalid transcript: {err}")))?;

        Ok(Transcript {
            text: response.transcript,
            // Sarvam does not report a confidence; the speech contract requires one.
            confidence: 1.0,
        })
    }

    async fn synthesize(&self, text: &str, voice: Voice) -> Result<AudioClip, SpeechError> {
        let speaker = if voice.name.trim().is_empty() {
            self.default_speaker.clone()
        } else {
            voice.name
        };
        let language = if voice.language.trim().is_empty() {
            "hi-IN".to_string()
        } else {
            voice.language
        };

        let body = self
            .http
            .synthesize(SynthesizeRequest {
                text: text.to_string(),
                speaker,
                language,
            })
            .await?;

        let response: SynthesizeResponse = serde_json::from_str(&body)
            .map_err(|err| SpeechError::Message(format!("sarvam: invalid synthesis: {err}")))?;
        let encoded = response.audios.into_iter().next().ok_or_else(|| {
            SpeechError::Message("sarvam: the synthesis response has no audio".into())
        })?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|err| SpeechError::Message(format!("sarvam: invalid base64 audio: {err}")))?;

        Ok(AudioClip {
            bytes,
            sample_rate: OUTPUT_SAMPLE_RATE,
        })
    }
}

#[derive(Debug, Deserialize)]
struct TranscribeResponse {
    transcript: String,
    #[serde(default, rename = "language_code")]
    _language_code: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SynthesizeResponse {
    audios: Vec<String>,
}

pub struct ReqwestSarvamHttp {
    client: reqwest::Client,
    api_key: String,
    base_url: String,
}

impl ReqwestSarvamHttp {
    pub fn new(api_key: impl Into<String>, base_url: impl Into<String>) -> Self {
        let base_url = base_url.into();

        Self {
            client: reqwest::Client::new(),
            api_key: api_key.into(),
            base_url: base_url.trim_end_matches('/').to_string(),
        }
    }

    fn endpoint(&self, path: &str) -> String {
        format!("{}/{path}", self.base_url)
    }
}

#[async_trait]
impl SarvamHttp for ReqwestSarvamHttp {
    async fn transcribe(&self, request: TranscribeRequest) -> Result<String, SpeechError> {
        let file = reqwest::multipart::Part::bytes(request.audio)
            .file_name("clip.wav")
            .mime_str("audio/wav")
            .map_err(http_error)?;

        let mut form = reqwest::multipart::Form::new()
            .text("model", request.model)
            .text("mode", request.mode)
            .part("file", file);
        if let Some(language) = request.language {
            form = form.text("language_code", language);
        }

        let response = self
            .client
            .post(self.endpoint("speech-to-text"))
            .header("api-subscription-key", &self.api_key)
            .multipart(form)
            .send()
            .await
            .map_err(http_error)?;

        read_body("transcribe", response).await
    }

    async fn synthesize(&self, request: SynthesizeRequest) -> Result<String, SpeechError> {
        let body = SynthesisBody {
            text: &request.text,
            target_language_code: &request.language,
            speaker: &request.speaker,
            model: SYNTHESIS_MODEL,
            speech_sample_rate: OUTPUT_SAMPLE_RATE,
        };

        let response = self
            .client
            .post(self.endpoint("text-to-speech"))
            .header("api-subscription-key", &self.api_key)
            .json(&body)
            .send()
            .await
            .map_err(http_error)?;

        read_body("synthesize", response).await
    }
}

#[derive(Debug, Serialize)]
struct SynthesisBody<'a> {
    text: &'a str,
    target_language_code: &'a str,
    speaker: &'a str,
    model: &'static str,
    speech_sample_rate: u32,
}

async fn read_body(action: &str, response: reqwest::Response) -> Result<String, SpeechError> {
    let status = response.status();
    if !status.is_success() {
        return Err(SpeechError::Message(format!(
            "sarvam: {action} failed with HTTP {status}"
        )));
    }

    response.text().await.map_err(http_error)
}

fn http_error(error: reqwest::Error) -> SpeechError {
    SpeechError::Message(format!("sarvam: {error}"))
}
