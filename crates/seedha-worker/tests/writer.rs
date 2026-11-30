use std::sync::Arc;

use chrono::Utc;
use seedha_worker::writer::{
    CallEventKind, CallEventRecord, EventWriter, MemorySink, SubmitOutcome,
};
use serde_json::json;
use uuid::Uuid;

fn request_id() -> Uuid {
    Uuid::from_u128(7)
}

fn record(kind: CallEventKind, index: usize) -> CallEventRecord {
    CallEventRecord::new(
        request_id(),
        Uuid::nil(),
        Utc::now(),
        kind,
        json!({ "index": index }),
    )
}

#[tokio::test]
async fn one_hundred_events_become_one_hundred_records() {
    let sink = Arc::new(MemorySink::new());
    let (writer, task) = EventWriter::channel(sink.clone());

    for index in 0..100 {
        assert_eq!(
            writer.submit(record(CallEventKind::LegState, index)),
            SubmitOutcome::Queued
        );
    }

    let dropped_audio = writer.dropped_audio_windows();
    drop(writer);
    task.run().await;

    assert_eq!(sink.len(), 100);
    assert_eq!(dropped_audio, 0);
    assert_eq!(sink.records()[0].payload, json!({ "index": 0 }));
    assert_eq!(sink.records()[99].payload, json!({ "index": 99 }));
    assert_eq!(sink.records()[0].request_id, request_id());
}

#[tokio::test]
async fn a_full_channel_drops_audio_windows_but_keeps_human_and_ended() {
    let sink = Arc::new(MemorySink::new());
    let (writer, task) = EventWriter::channel(sink.clone());

    for index in 0..1024 {
        assert_eq!(
            writer.submit(record(CallEventKind::AudioWindow, index)),
            SubmitOutcome::Queued
        );
    }

    assert_eq!(
        writer.submit(record(CallEventKind::AudioWindow, 1024)),
        SubmitOutcome::Dropped
    );
    assert_eq!(
        writer.submit(record(CallEventKind::HumanDetected, 0)),
        SubmitOutcome::Queued
    );
    assert_eq!(
        writer.submit(record(CallEventKind::Ended, 0)),
        SubmitOutcome::Queued
    );

    let dropped_audio = writer.dropped_audio_windows();
    let dropped_total = writer.dropped_total();
    drop(writer);
    task.run().await;

    assert_eq!(dropped_audio, 1);
    assert_eq!(dropped_total, 1);
    assert_eq!(sink.count_kind(CallEventKind::AudioWindow), 1024);
    assert_eq!(sink.count_kind(CallEventKind::HumanDetected), 1);
    assert_eq!(sink.count_kind(CallEventKind::Ended), 1);
    assert_eq!(sink.len(), 1026);
}
