use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};
use seedha_worker::writer::{CallEventKind, CallEventRecord};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::broadcast;
use uuid::Uuid;

const EVENT_CHANNEL_CAPACITY: usize = 256;

#[derive(Debug, Clone, Serialize)]
pub struct LiveEvent {
    pub seq: u64,
    pub at: DateTime<Utc>,
    pub request_id: Uuid,
    pub leg_id: Uuid,
    pub kind: CallEventKind,
    pub data: Value,
}

pub struct Subscription {
    pub history: Vec<LiveEvent>,
    pub receiver: broadcast::Receiver<LiveEvent>,
}

#[derive(Clone, Default)]
pub struct EventBus {
    inner: Arc<Mutex<HashMap<Uuid, RequestLog>>>,
}

#[derive(Default)]
struct RequestLog {
    seq: u64,
    events: Vec<LiveEvent>,
    sender: Option<broadcast::Sender<LiveEvent>>,
}

impl EventBus {
    pub fn open(&self, request_id: Uuid) {
        let mut inner = self.inner.lock().expect("event bus");

        inner.entry(request_id).or_insert_with(|| {
            let (sender, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
            RequestLog {
                seq: 0,
                events: Vec::new(),
                sender: Some(sender),
            }
        });
    }

    pub fn publish(&self, record: CallEventRecord) {
        let mut inner = self.inner.lock().expect("event bus");
        let log = inner.entry(record.request_id).or_insert_with(|| {
            let (sender, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
            RequestLog {
                seq: 0,
                events: Vec::new(),
                sender: Some(sender),
            }
        });

        log.seq += 1;
        let event = LiveEvent {
            seq: log.seq,
            at: record.at,
            request_id: record.request_id,
            leg_id: record.leg_id,
            kind: record.kind,
            data: record.payload,
        };

        log.events.push(event.clone());

        if let Some(sender) = &log.sender {
            let _ = sender.send(event);
        }
    }

    pub fn subscribe(&self, request_id: Uuid, after: u64) -> Option<Subscription> {
        let mut inner = self.inner.lock().expect("event bus");
        let log = inner.get_mut(&request_id)?;

        let receiver = match &log.sender {
            Some(sender) => sender.subscribe(),
            None => {
                let (sender, receiver) = broadcast::channel(1);
                drop(sender);
                receiver
            }
        };

        let history = log
            .events
            .iter()
            .filter(|event| event.seq > after)
            .cloned()
            .collect();

        Some(Subscription { history, receiver })
    }

    pub fn history_after(&self, request_id: Uuid, after: u64) -> Vec<LiveEvent> {
        let inner = self.inner.lock().expect("event bus");

        inner
            .get(&request_id)
            .map(|log| {
                log.events
                    .iter()
                    .filter(|event| event.seq > after)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn close(&self, request_id: Uuid) {
        let mut inner = self.inner.lock().expect("event bus");

        if let Some(log) = inner.get_mut(&request_id) {
            log.sender = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(request_id: Uuid, kind: CallEventKind) -> CallEventRecord {
        CallEventRecord::new(
            request_id,
            Uuid::new_v4(),
            Utc::now(),
            kind,
            serde_json::json!({}),
        )
    }

    #[tokio::test]
    async fn live_events_and_history_share_one_sequence() {
        let bus = EventBus::default();
        let request_id = Uuid::new_v4();
        bus.open(request_id);

        let mut live = bus.subscribe(request_id, 0).expect("an open request");
        bus.publish(record(request_id, CallEventKind::Answered));
        bus.publish(record(request_id, CallEventKind::Prompt));

        let first = live.receiver.recv().await.expect("first event");
        let second = live.receiver.recv().await.expect("second event");
        assert_eq!((first.seq, second.seq), (1, 2));
        assert!(live.history.is_empty());

        let mut resumed = bus
            .subscribe(request_id, 1)
            .expect("the request is still open");
        assert_eq!(resumed.history.len(), 1);
        assert_eq!(resumed.history[0].seq, 2);

        bus.close(request_id);

        assert!(matches!(
            resumed.receiver.recv().await,
            Err(broadcast::error::RecvError::Closed)
        ));
    }
}
