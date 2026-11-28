use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{NaiveDate, Utc};
use seedha_adapters::model::{ModelClient, ModelError};
use seedha_adapters::speech::{Speech, SpeechError, Transcript, Voice};
use seedha_adapters::telephony::{
    AudioChunk, AudioClip, AudioEncoding, LegHandle, Telephony, TelephonyError, TelephonyEvent,
};
use seedha_core::{
    CallBelief, ConsentRecord, Decision, EndReason, EntryPoint, EscalationLevel, IssueKind, Menu,
};
use seedha_worker::leg_runner::{LegOutcome, LegRunner};
use tokio::sync::{broadcast, Notify};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

struct TestTelephony {
    sender: broadcast::Sender<TelephonyEvent>,
    handle: LegHandle,
    dialed: Notify,
}

impl TestTelephony {
    fn new() -> Self {
        let (sender, _) = broadcast::channel(16);

        Self {
            sender,
            handle: LegHandle::new(Uuid::new_v4()),
            dialed: Notify::new(),
        }
    }

    fn emit(&self, event: TelephonyEvent) {
        self.sender.send(event).expect("the runner is listening");
    }
}

#[async_trait]
impl Telephony for TestTelephony {
    async fn dial(&self, _: Uuid, _: &EntryPoint) -> Result<LegHandle, TelephonyError> {
        self.dialed.notify_one();
        Ok(self.handle)
    }

    async fn dial_user(&self, _: Uuid, _: &str) -> Result<LegHandle, TelephonyError> {
        Ok(LegHandle::new(Uuid::new_v4()))
    }

    async fn press(&self, _: &LegHandle, _: char) -> Result<(), TelephonyError> {
        Ok(())
    }

    async fn speak(&self, _: &LegHandle, _: AudioClip) -> Result<(), TelephonyError> {
        Ok(())
    }

    async fn bridge(&self, _: &LegHandle, _: &LegHandle) -> Result<(), TelephonyError> {
        Ok(())
    }

    async fn hangup(&self, _: &LegHandle) -> Result<(), TelephonyError> {
        Ok(())
    }

    fn subscribe(&self) -> broadcast::Receiver<TelephonyEvent> {
        self.sender.subscribe()
    }
}

#[derive(Default)]
struct RecordingSpeech {
    chunks: Mutex<Vec<AudioChunk>>,
}

impl RecordingSpeech {
    fn transcribed(&self) -> Vec<AudioChunk> {
        self.chunks.lock().expect("speech log").clone()
    }
}

#[async_trait]
impl Speech for RecordingSpeech {
    async fn transcribe(&self, chunk: AudioChunk) -> Result<Transcript, SpeechError> {
        self.chunks.lock().expect("speech log").push(chunk);

        Ok(Transcript {
            text: "Yes, speaking. How can I help?".into(),
            confidence: 1.0,
        })
    }

    async fn synthesize(&self, text: &str, _: Voice) -> Result<AudioClip, SpeechError> {
        Ok(AudioClip {
            bytes: text.as_bytes().to_vec(),
            sample_rate: 8_000,
        })
    }
}

struct UnusedModel;

#[async_trait]
impl ModelClient for UnusedModel {
    async fn decide(
        &self,
        _: &CallBelief,
        _: Option<&Menu>,
    ) -> Result<Decision, ModelError> {
        panic!("a human turn must not ask the model");
    }
}

fn entry() -> EntryPoint {
    EntryPoint {
        id: Uuid::new_v4(),
        company: "Airtel".into(),
        issue_kind: IssueKind::BroadbandOutage,
        channel: "a".into(),
        department: "broadband technical".into(),
        level: EscalationLevel::FrontLine,
        expected_wait_s: 420,
        opens_at: 0,
        closes_at: 24,
        ask_template: "a line test and a credit note".into(),
        active: true,
    }
}

fn noise(len: usize, rms: f64) -> Vec<i16> {
    let mut state = 0x5eed_1234_abcd_9876u64;
    let amplitude = rms * 3.0f64.sqrt();

    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let unit = (state >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0;
            (unit * amplitude).round() as i16
        })
        .collect()
}

fn rms(bytes: &[u8]) -> f64 {
    let samples: Vec<i16> = bytes
        .chunks_exact(2)
        .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    let power: f64 = samples
        .iter()
        .map(|&sample| f64::from(sample) * f64::from(sample))
        .sum();
    (power / samples.len() as f64).sqrt()
}

#[tokio::test]
async fn the_runner_cleans_a_pcm_media_chunk_before_transcribing_it() {
    let telephony = Arc::new(TestTelephony::new());
    let speech = Arc::new(RecordingSpeech::default());
    let noisy = noise(8_000, 300.0);
    let bytes: Vec<u8> = noisy.iter().flat_map(|sample| sample.to_le_bytes()).collect();

    let runner = LegRunner::new(
        Uuid::new_v4(),
        Uuid::new_v4(),
        entry(),
        telephony.clone(),
        speech.clone(),
        Arc::new(UnusedModel),
        CancellationToken::new(),
    )
    .with_consent(Some(ConsentRecord::granted(Utc::now(), false)))
    .with_user_phone("+919812345678")
    .with_today(NaiveDate::from_ymd_opt(2026, 11, 27).expect("fixed date"));

    let task = tokio::spawn(runner.run());
    telephony.dialed.notified().await;

    let handle = telephony.handle;
    telephony.emit(TelephonyEvent::Answered {
        leg: handle,
        at: Utc::now(),
    });
    telephony.emit(TelephonyEvent::Media {
        leg: handle,
        chunk: AudioChunk {
            bytes: bytes.clone(),
            sample_rate: 8_000,
            channels: 1,
            encoding: AudioEncoding::Pcm16Le,
            at_ms: 500,
            speech: 0.0,
            music: 0.0,
        },
    });
    telephony.emit(TelephonyEvent::Ended {
        leg: handle,
        reason: EndReason::Completed,
    });

    let outcome = tokio::time::timeout(std::time::Duration::from_secs(10), task)
        .await
        .expect("the runner finishes")
        .expect("the runner task");

    assert!(matches!(
        outcome,
        LegOutcome::Ended {
            reason: EndReason::Completed,
            ..
        }
    ));

    let received = speech.transcribed();
    assert_eq!(received.len(), 1, "the transcript path still runs");
    let chunk = &received[0];
    assert_eq!(chunk.encoding, AudioEncoding::Pcm16Le);
    assert_eq!(chunk.sample_rate, 8_000);
    assert_eq!(chunk.channels, 1);
    assert_eq!(chunk.at_ms, 500);
    assert_eq!(chunk.bytes.len(), bytes.len());
    assert_ne!(chunk.bytes, bytes, "the chunk must be cleaned");
    assert!(
        chunk.speech < 0.2,
        "noise-only VAD was {:.3}",
        chunk.speech
    );
    assert!(
        rms(&chunk.bytes) < rms(&bytes) * 0.5,
        "cleaned RMS {:.1} should be well under the noisy {:.1}",
        rms(&chunk.bytes),
        rms(&bytes)
    );
}
