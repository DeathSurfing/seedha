use async_trait::async_trait;
use chrono::{DateTime, Utc};
use seedha_core::leg::EndReason;
use seedha_core::menu::MenuItem;
use seedha_core::EntryPoint;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use uuid::Uuid;

pub mod denoise;
pub mod mock;
pub mod pcm;
pub mod trace;
pub mod twilio;

pub use denoise::{Activity, Denoiser};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LegHandle(Uuid);

impl LegHandle {
    pub fn new(id: Uuid) -> Self {
        Self(id)
    }

    pub fn id(self) -> Uuid {
        self.0
    }
}

impl From<Uuid> for LegHandle {
    fn from(id: Uuid) -> Self {
        Self(id)
    }
}

impl std::fmt::Display for LegHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioEncoding {
    Text,
    Wav,
    Pcm16Le,
    Mulaw8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioChunk {
    pub bytes: Vec<u8>,
    pub sample_rate: u32,
    pub channels: u8,
    pub encoding: AudioEncoding,
    pub at_ms: u64,
    pub speech: f32,
    pub music: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioClip {
    pub bytes: Vec<u8>,
    pub sample_rate: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TelephonyEvent {
    Answered {
        leg: LegHandle,
        at: DateTime<Utc>,
    },
    Prompt {
        leg: LegHandle,
        text: String,
        options: Vec<MenuItem>,
    },
    HoldStarted {
        leg: LegHandle,
    },
    Media {
        leg: LegHandle,
        chunk: AudioChunk,
    },
    Ended {
        leg: LegHandle,
        reason: EndReason,
    },
}

impl TelephonyEvent {
    pub fn leg(&self) -> LegHandle {
        match self {
            Self::Answered { leg, .. }
            | Self::Prompt { leg, .. }
            | Self::HoldStarted { leg }
            | Self::Media { leg, .. }
            | Self::Ended { leg, .. } => *leg,
        }
    }
}

#[async_trait]
pub trait Telephony: Send + Sync {
    async fn dial(&self, request_id: Uuid, entry: &EntryPoint)
        -> Result<LegHandle, TelephonyError>;
    async fn dial_user(&self, request_id: Uuid, phone: &str) -> Result<LegHandle, TelephonyError>;
    async fn press(&self, handle: &LegHandle, digit: char) -> Result<(), TelephonyError>;
    async fn speak(&self, handle: &LegHandle, clip: AudioClip) -> Result<(), TelephonyError>;
    async fn bridge(&self, agent: &LegHandle, user: &LegHandle) -> Result<(), TelephonyError>;
    async fn hangup(&self, handle: &LegHandle) -> Result<(), TelephonyError>;
    fn subscribe(&self) -> broadcast::Receiver<TelephonyEvent>;
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TelephonyError {
    #[error("telephony: unknown leg {0}")]
    UnknownLeg(LegHandle),
    #[error("telephony: leg {0} already ended")]
    Ended(LegHandle),
    #[error("telephony: the trace has no unused leg")]
    NoTraceLeft,
    #[error("telephony: {0}")]
    Message(String),
}
