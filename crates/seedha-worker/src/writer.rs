use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use uuid::Uuid;

const NORMAL_CAPACITY: usize = 1024;
const BATCH_SIZE: usize = 64;
const FLUSH_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallEventKind {
    Answered,
    Prompt,
    Decision,
    Action,
    Hold,
    HumanDetected,
    Verified,
    Brief,
    Bridged,
    Outcome,
    Ended,
    AudioWindow,
    LegState,
}

impl CallEventKind {
    pub fn is_critical(self) -> bool {
        matches!(
            self,
            Self::HumanDetected
                | Self::Verified
                | Self::Brief
                | Self::Bridged
                | Self::Outcome
                | Self::Ended
        )
    }

    pub fn is_audio_window(self) -> bool {
        matches!(self, Self::AudioWindow)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallEventRecord {
    pub request_id: Uuid,
    pub leg_id: Uuid,
    pub at: DateTime<Utc>,
    pub kind: CallEventKind,
    pub payload: serde_json::Value,
}

impl CallEventRecord {
    pub fn new(
        request_id: Uuid,
        leg_id: Uuid,
        at: DateTime<Utc>,
        kind: CallEventKind,
        payload: serde_json::Value,
    ) -> Self {
        Self {
            request_id,
            leg_id,
            at,
            kind,
            payload,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriterError(pub String);

impl fmt::Display for WriterError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "writer: {}", self.0)
    }
}

impl std::error::Error for WriterError {}

#[async_trait]
pub trait EventSink: Send + Sync {
    async fn append(&self, records: &[CallEventRecord]) -> Result<(), WriterError>;
}

#[derive(Debug, Clone, Default)]
pub struct MemorySink {
    records: Arc<Mutex<Vec<CallEventRecord>>>,
}

impl MemorySink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn records(&self) -> Vec<CallEventRecord> {
        self.records.lock().expect("memory sink").clone()
    }

    pub fn len(&self) -> usize {
        self.records.lock().expect("memory sink").len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.lock().expect("memory sink").is_empty()
    }

    pub fn count_kind(&self, kind: CallEventKind) -> usize {
        self.records
            .lock()
            .expect("memory sink")
            .iter()
            .filter(|record| record.kind == kind)
            .count()
    }
}

#[async_trait]
impl EventSink for MemorySink {
    async fn append(&self, records: &[CallEventRecord]) -> Result<(), WriterError> {
        self.records
            .lock()
            .expect("memory sink")
            .extend_from_slice(records);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmitOutcome {
    Queued,
    Dropped,
    Closed,
}

#[derive(Clone)]
pub struct EventWriter {
    critical: mpsc::UnboundedSender<CallEventRecord>,
    normal: mpsc::Sender<CallEventRecord>,
    dropped_audio_windows: Arc<AtomicU64>,
    dropped_total: Arc<AtomicU64>,
}

impl EventWriter {
    pub fn channel(sink: Arc<dyn EventSink>) -> (Self, EventWriterTask) {
        let (critical_tx, critical_rx) = mpsc::unbounded_channel();
        let (normal_tx, normal_rx) = mpsc::channel(NORMAL_CAPACITY);

        let writer = Self {
            critical: critical_tx,
            normal: normal_tx,
            dropped_audio_windows: Arc::new(AtomicU64::new(0)),
            dropped_total: Arc::new(AtomicU64::new(0)),
        };

        let task = EventWriterTask {
            critical: critical_rx,
            normal: normal_rx,
            sink,
        };

        (writer, task)
    }

    pub fn submit(&self, record: CallEventRecord) -> SubmitOutcome {
        if record.kind.is_critical() {
            return match self.critical.send(record) {
                Ok(()) => SubmitOutcome::Queued,
                Err(_) => SubmitOutcome::Closed,
            };
        }

        match self.normal.try_send(record) {
            Ok(()) => SubmitOutcome::Queued,
            Err(mpsc::error::TrySendError::Full(record)) => {
                // A full channel cannot evict a queued record, so the incoming
                // record is the loss. Audio windows are the expected casualty.
                self.dropped_total.fetch_add(1, Ordering::Relaxed);
                if record.kind.is_audio_window() {
                    self.dropped_audio_windows.fetch_add(1, Ordering::Relaxed);
                }
                SubmitOutcome::Dropped
            }
            Err(mpsc::error::TrySendError::Closed(_)) => SubmitOutcome::Closed,
        }
    }

    pub fn dropped_audio_windows(&self) -> u64 {
        self.dropped_audio_windows.load(Ordering::Relaxed)
    }

    pub fn dropped_total(&self) -> u64 {
        self.dropped_total.load(Ordering::Relaxed)
    }
}

pub struct EventWriterTask {
    critical: mpsc::UnboundedReceiver<CallEventRecord>,
    normal: mpsc::Receiver<CallEventRecord>,
    sink: Arc<dyn EventSink>,
}

impl EventWriterTask {
    pub async fn run(mut self) {
        let mut batch = Vec::with_capacity(BATCH_SIZE);
        let mut critical_open = true;
        let mut normal_open = true;
        let mut flush_tick = tokio::time::interval(FLUSH_INTERVAL);
        flush_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        loop {
            if !critical_open && !normal_open {
                break;
            }

            tokio::select! {
                biased;
                message = self.critical.recv(), if critical_open => {
                    match message {
                        Some(record) => batch.push(record),
                        None => critical_open = false,
                    }
                }
                message = self.normal.recv(), if normal_open => {
                    match message {
                        Some(record) => batch.push(record),
                        None => normal_open = false,
                    }
                }
                _ = flush_tick.tick(), if !batch.is_empty() => {
                    self.flush(&mut batch).await;
                }
            }

            if batch.len() >= BATCH_SIZE {
                self.flush(&mut batch).await;
            }
        }

        self.flush(&mut batch).await;
    }

    async fn flush(&self, batch: &mut Vec<CallEventRecord>) {
        if batch.is_empty() {
            return;
        }

        match self.sink.append(batch).await {
            Ok(()) => batch.clear(),
            Err(error) => {
                tracing::error!(
                    records = batch.len(),
                    error = %error,
                    "the event sink rejected a batch; keeping it for the next flush"
                );
            }
        }
    }
}
