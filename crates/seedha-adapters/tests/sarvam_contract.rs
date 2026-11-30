use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use seedha_adapters::speech::sarvam::{
    SarvamConfig, SarvamHttp, SarvamSpeech, SynthesizeRequest, TranscribeRequest,
};
use seedha_adapters::speech::{Speech, SpeechError, Transcript, Voice};
use seedha_adapters::telephony::{AudioChunk, AudioClip, AudioEncoding};

const TRANSCRIBE_CASSETTE: &str = include_str!("cassettes/sarvam_transcribe.json");
const SYNTHESIZE_BODY: &str = r#"{"request_id":"tts-1","audios":["aGVsbG8="]}"#;

#[derive(Default)]
struct FakeSarvamHttp {
    transcribe_body: String,
    synthesize_body: String,
    transcribe_request: Mutex<Option<TranscribeRequest>>,
    synthesize_request: Mutex<Option<SynthesizeRequest>>,
}

impl FakeSarvamHttp {
    fn new(transcribe_body: &str, synthesize_body: &str) -> Self {
        Self {
            transcribe_body: transcribe_body.to_string(),
            synthesize_body: synthesize_body.to_string(),
            ..Self::default()
        }
    }

    fn sent_transcribe(&self) -> TranscribeRequest {
        self.transcribe_request
            .lock()
            .expect("fake sarvam")
            .clone()
            .expect("transcribe was called")
    }

    fn sent_synthesize(&self) -> SynthesizeRequest {
        self.synthesize_request
            .lock()
            .expect("fake sarvam")
            .clone()
            .expect("synthesize was called")
    }
}

#[async_trait]
impl SarvamHttp for FakeSarvamHttp {
    async fn transcribe(&self, request: TranscribeRequest) -> Result<String, SpeechError> {
        *self.transcribe_request.lock().expect("fake sarvam") = Some(request);
        Ok(self.transcribe_body.clone())
    }

    async fn synthesize(&self, request: SynthesizeRequest) -> Result<String, SpeechError> {
        *self.synthesize_request.lock().expect("fake sarvam") = Some(request);
        Ok(self.synthesize_body.clone())
    }
}

fn config() -> SarvamConfig {
    SarvamConfig::new("test_key", "https://api.sarvam.ai", "anushka")
}

fn chunk() -> AudioChunk {
    AudioChunk {
        bytes: vec![0x52, 0x49, 0x46, 0x46],
        sample_rate: 8_000,
        channels: 1,
        encoding: AudioEncoding::Wav,
        at_ms: 120,
        speech: 0.93,
        music: 0.02,
    }
}

#[tokio::test]
async fn a_recorded_codemix_transcript_is_parsed() {
    let http = Arc::new(FakeSarvamHttp::new(TRANSCRIBE_CASSETTE, SYNTHESIZE_BODY));
    let speech = SarvamSpeech::with_http(config(), http.clone());

    let transcript = speech.transcribe(chunk()).await.expect("transcribe");

    assert_eq!(
        transcript,
        Transcript {
            text:
                "Sir, main Priya bol rahi hoon Airtel broadband technical se. Aap ka issue kya hai?"
                    .into(),
            confidence: 1.0,
        }
    );
    assert_eq!(
        http.sent_transcribe(),
        TranscribeRequest {
            audio: vec![0x52, 0x49, 0x46, 0x46],
            model: "saaras:v4".into(),
            mode: "codemix".into(),
            language: None,
        }
    );
}

#[tokio::test]
async fn the_base64_audio_is_decoded() {
    let http = Arc::new(FakeSarvamHttp::new(TRANSCRIBE_CASSETTE, SYNTHESIZE_BODY));
    let speech = SarvamSpeech::with_http(config(), http.clone());

    let clip = speech
        .synthesize(
            "Namaste, main Seedha ka assistant hoon.",
            Voice::new("anushka", "hi-IN"),
        )
        .await
        .expect("synthesize");

    assert_eq!(
        clip,
        AudioClip {
            bytes: b"hello".to_vec(),
            sample_rate: 8_000,
        }
    );
    assert_eq!(
        http.sent_synthesize(),
        SynthesizeRequest {
            text: "Namaste, main Seedha ka assistant hoon.".into(),
            speaker: "anushka".into(),
            language: "hi-IN".into(),
        }
    );
}

#[tokio::test]
async fn an_empty_voice_uses_the_default_speaker() {
    let http = Arc::new(FakeSarvamHttp::new(TRANSCRIBE_CASSETTE, SYNTHESIZE_BODY));
    let speech = SarvamSpeech::with_http(config(), http.clone());

    speech
        .synthesize("Ek minute please.", Voice::new("", "hi-IN"))
        .await
        .expect("synthesize");

    assert_eq!(http.sent_synthesize().speaker, "anushka");
}

#[tokio::test]
async fn pcm_audio_is_sent_in_a_wav_container() {
    let http = Arc::new(FakeSarvamHttp::new(TRANSCRIBE_CASSETTE, SYNTHESIZE_BODY));
    let speech = SarvamSpeech::with_http(config(), http.clone());
    let pcm = vec![0x01, 0x00, 0x02, 0x00];
    let mut audio = chunk();
    audio.encoding = AudioEncoding::Pcm16Le;
    audio.bytes = pcm.clone();

    speech.transcribe(audio).await.expect("transcribe");

    let sent = http.sent_transcribe().audio;
    assert_eq!(&sent[..4], b"RIFF");
    assert_eq!(&sent[8..12], b"WAVE");
    assert_eq!(
        u32::from_le_bytes(sent[24..28].try_into().expect("rate")),
        8_000
    );
    assert_eq!(
        u16::from_le_bytes(sent[22..24].try_into().expect("channels")),
        1
    );
    assert_eq!(sent.len(), 44 + pcm.len());
    assert_eq!(&sent[44..], pcm.as_slice());
    assert_ne!(sent, pcm);
}

#[tokio::test]
async fn a_response_without_audio_is_rejected() {
    let http = Arc::new(FakeSarvamHttp::new(TRANSCRIBE_CASSETTE, r#"{"audios":[]}"#));
    let speech = SarvamSpeech::with_http(config(), http);

    let error = speech
        .synthesize("Ek minute please.", Voice::default())
        .await
        .expect_err("no audio");

    assert_eq!(
        error.to_string(),
        "speech: sarvam: the synthesis response has no audio"
    );
}
