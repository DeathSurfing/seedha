//! HTTP client for the System 1 detector sidecar.

use std::time::Duration;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Frame {
    pub t_ms: u64,
    pub speech: f32,
    pub music: f32,
    pub silence: f32,
    pub energy: f32,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct MusicWindow {
    pub start_ms: u64,
    pub end_ms: u64,
    pub music: f32,
    pub model: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SpeechMark {
    pub at_ms: u64,
    pub kind: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct IngestResponse {
    pub frames: Vec<Frame>,
    #[serde(default)]
    pub music_confirmed: bool,
    #[serde(default)]
    pub music_start_ms: Option<u64>,
    #[serde(default)]
    pub windows: Vec<MusicWindow>,
    #[serde(default)]
    pub speech_marks: Vec<SpeechMark>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Health {
    pub status: String,
    pub music_model: String,
    pub music_license: String,
    pub music_size_mb: f64,
    pub silero: String,
    pub offline: bool,
    pub sample_rate: u32,
    pub frame_ms: u64,
    pub window_ms: u64,
    pub hop_ms: u64,
}

#[derive(Debug, Clone)]
pub struct DetectorClient {
    base: String,
    stream: String,
    http: reqwest::Client,
    pub health: Option<Health>,
    pub frames: Vec<Frame>,
    pub windows: Vec<MusicWindow>,
    pub speech_marks: Vec<SpeechMark>,
    pub errors: u32,
}

impl DetectorClient {
    pub fn new(base: impl Into<String>, stream: impl Into<String>) -> Self {
        Self {
            base: base.into().trim_end_matches('/').to_string(),
            stream: stream.into(),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(10))
                .build()
                .expect("detector http client"),
            health: None,
            frames: Vec::new(),
            windows: Vec::new(),
            speech_marks: Vec::new(),
            errors: 0,
        }
    }

    pub async fn health(&mut self) -> Result<Health, String> {
        let response = self
            .http
            .get(format!("{}/health", self.base))
            .send()
            .await
            .map_err(|error| format!("detector health failed: {error}"))?;
        if !response.status().is_success() {
            return Err(format!("detector health returned {}", response.status()));
        }
        let health: Health = response
            .json()
            .await
            .map_err(|error| format!("detector health json: {error}"))?;
        self.health = Some(health.clone());
        Ok(health)
    }

    pub async fn ingest(&mut self, start_ms: u64, pcm: &[u8]) -> Result<IngestResponse, String> {
        let response = self
            .http
            .post(format!("{}/ingest", self.base))
            .query(&[
                ("stream", self.stream.as_str()),
                ("start_ms", &start_ms.to_string()),
            ])
            .header("content-type", "application/octet-stream")
            .body(pcm.to_vec())
            .send()
            .await
            .map_err(|error| {
                self.errors += 1;
                format!("detector ingest failed: {error}")
            })?;

        if !response.status().is_success() {
            self.errors += 1;
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(format!("detector ingest returned {status}: {body}"));
        }

        let ingest: IngestResponse = response
            .json()
            .await
            .map_err(|error| format!("detector ingest json: {error}"))?;
        self.frames.extend(ingest.frames.iter().cloned());
        self.windows.extend(ingest.windows.iter().cloned());
        self.speech_marks
            .extend(ingest.speech_marks.iter().cloned());
        Ok(ingest)
    }

    pub fn frames_between(&self, start_ms: u64, end_ms: u64) -> Vec<(u64, f32)> {
        self.frames
            .iter()
            .filter(|frame| frame.t_ms >= start_ms && frame.t_ms < end_ms)
            .map(|frame| (frame.t_ms, frame.speech))
            .collect()
    }
}
