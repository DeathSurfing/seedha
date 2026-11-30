use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Instant,
};

use seedha_line_protocol::{AgentRole, LineEvent};
use tokio::sync::{broadcast, mpsc, Mutex, Notify, RwLock};

use crate::{
    clips::Clips,
    events::UiEvent,
    evidence::{Evidence, EvidenceRecorder},
};

#[derive(Clone)]
pub struct AppState {
    pub observer_token: String,
    pub started_at: Instant,
    pub events: broadcast::Sender<UiEvent>,
    pub history: Arc<RwLock<Vec<UiEvent>>>,
    pub sessions: Arc<Mutex<HashMap<String, RoleSession>>>,
    pub joined: Arc<Notify>,
    pub command_tx: Arc<RwLock<Option<mpsc::Sender<Command>>>>,
    pub audio: Arc<RwLock<HashMap<String, Vec<u8>>>>,
    pub evidence: Arc<Mutex<Option<EvidenceRecorder>>>,
    pub running: Arc<AtomicBool>,
    pub line_url: String,
    pub detector_url: String,
    pub detector_enabled: bool,
    pub detector_bypass: Option<String>,
    pub evidence_dir: PathBuf,
    pub model_name: String,
    pub clips: Clips,
}

#[derive(Debug, Clone)]
pub struct RoleSession {
    pub role: AgentRole,
    pub token: String,
    pub tx: broadcast::Sender<LineEvent>,
}

#[derive(Debug)]
pub enum Command {
    Say {
        token: String,
        text: String,
        audio: Option<Vec<u8>>,
        audio_ms: u64,
        final_segment: bool,
        source: String,
        latency_ms: u32,
    },
    Transfer {
        token: String,
        department: String,
        reason: String,
    },
    Telemetry {
        token: String,
        agent: String,
        kind: String,
        name: String,
        args: String,
        result: String,
        data: serde_json::Value,
    },
    Leave {
        token: String,
    },
}

impl AppState {
    pub fn new(clips: Clips) -> Self {
        let (events, _) = broadcast::channel(1024);
        let observer_token = std::env::var("OBSERVER_TOKEN")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "dev-observer-token".to_string());
        let detector_url =
            std::env::var("SYSTEM1_URL").unwrap_or_else(|_| "http://127.0.0.1:11502".to_string());
        let bypass = detector_bypass();
        let detector_enabled = std::env::var("LINE_DETECTOR")
            .map(|value| value.trim().eq_ignore_ascii_case("on"))
            .unwrap_or(true)
            && bypass.is_none();

        let evidence_dir = std::env::var("LINE_EVIDENCE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir().join("opencode").join("seedha-line"));

        Self {
            observer_token,
            started_at: Instant::now(),
            events,
            history: Arc::new(RwLock::new(Vec::new())),
            sessions: Arc::new(Mutex::new(HashMap::new())),
            joined: Arc::new(Notify::new()),
            command_tx: Arc::new(RwLock::new(None)),
            audio: Arc::new(RwLock::new(HashMap::new())),
            evidence: Arc::new(Mutex::new(None)),
            running: Arc::new(AtomicBool::new(false)),
            line_url: std::env::var("LINE_URL")
                .unwrap_or_else(|_| "http://127.0.0.1:8080".to_string()),
            detector_url,
            detector_enabled,
            detector_bypass: bypass,
            evidence_dir,
            model_name: std::env::var("LINE_MODEL")
                .or_else(|_| std::env::var("LLAMA_MODEL"))
                .unwrap_or_else(|_| "qwen3.5-4b".to_string()),
            clips,
        }
    }

    pub async fn emit(&self, event: UiEvent) {
        self.history.write().await.push(event.clone());
        let _ = self.events.send(event.clone());
        if let Some(recorder) = self.evidence.lock().await.as_mut() {
            recorder.ui(event);
        }
    }

    pub async fn history(&self) -> Vec<UiEvent> {
        self.history.read().await.clone()
    }

    pub async fn store_audio(&self, bytes: Vec<u8>) -> String {
        let id = format!("reply-{}.wav", uuid::Uuid::new_v4());
        self.audio.write().await.insert(id.clone(), bytes);
        format!("/audio/{id}")
    }

    pub async fn audio(&self, name: &str) -> Option<Vec<u8>> {
        self.audio.read().await.get(name).cloned()
    }

    pub async fn set_evidence(&self, recorder: EvidenceRecorder) {
        *self.evidence.lock().await = Some(recorder);
    }

    pub async fn evidence(&self) -> Option<Evidence> {
        self.evidence
            .lock()
            .await
            .as_ref()
            .map(|recorder| recorder.evidence().clone())
    }

    pub async fn write_evidence(&self) -> Option<PathBuf> {
        let recorder = self.evidence.lock().await.as_ref().cloned()?;
        recorder.write(&self.evidence_dir).ok()
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn audio_skipped(&self) -> bool {
        std::env::var("DEMO_NO_AUDIO").is_ok_and(|value| value.trim() == "1")
    }

    pub fn try_start(&self) -> bool {
        !self.running.swap(true, Ordering::SeqCst)
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
    }

    pub async fn reset(&self) {
        self.history.write().await.clear();
        self.audio.write().await.clear();
        *self.evidence.lock().await = None;
    }
}

fn detector_bypass() -> Option<String> {
    if std::env::var("DEMO_DETECTOR").is_ok_and(|value| value.trim().eq_ignore_ascii_case("off")) {
        return Some("DEMO_DETECTOR=off bypasses detection".into());
    }
    if std::env::var("DEMO_NO_AUDIO").is_ok_and(|value| value.trim() == "1") {
        return Some("DEMO_NO_AUDIO=1 bypasses detection".into());
    }
    if std::env::var("DEMO_HOLD_SCALE").is_ok_and(|value| value.trim() == "0") {
        return Some("DEMO_HOLD_SCALE=0 bypasses detection".into());
    }
    if std::env::var("LINE_DETECTOR").is_ok_and(|value| value.trim().eq_ignore_ascii_case("off")) {
        return Some("LINE_DETECTOR=off bypasses detection".into());
    }
    None
}
