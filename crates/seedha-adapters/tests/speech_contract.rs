use seedha_adapters::speech::mock::MockSpeech;
use seedha_adapters::speech::{Speech, SpeechError, Transcript, Voice};
use seedha_adapters::telephony::{AudioChunk, AudioClip, AudioEncoding};

fn chunk(text: &str) -> AudioChunk {
    AudioChunk {
        bytes: text.as_bytes().to_vec(),
        sample_rate: 8_000,
        channels: 1,
        encoding: AudioEncoding::Text,
        at_ms: 0,
        speech: 1.0,
        music: 0.0,
    }
}

#[tokio::test]
async fn the_mock_transcribes_the_audio_bytes() {
    let speech = MockSpeech::new();

    let transcript = speech
        .transcribe(chunk("Hello, this is Priya. How can I help you?"))
        .await
        .expect("transcription");

    assert_eq!(
        transcript,
        Transcript {
            text: "Hello, this is Priya. How can I help you?".into(),
            confidence: 1.0,
        }
    );
}

#[tokio::test]
async fn the_mock_synthesizes_the_text_bytes() {
    let speech = MockSpeech::new();

    let clip = speech
        .synthesize(
            "Could you transfer me to the broadband technical team?",
            Voice::default(),
        )
        .await
        .expect("synthesis");

    assert_eq!(
        clip,
        AudioClip {
            bytes: b"Could you transfer me to the broadband technical team?".to_vec(),
            sample_rate: 8_000,
        }
    );
}

#[tokio::test]
async fn the_mock_rejects_a_payload_that_is_not_utf8() {
    let speech = MockSpeech::new();
    let mut audio = chunk("");
    audio.bytes = vec![0xff, 0xfe];

    let error = speech.transcribe(audio).await.expect_err("invalid utf-8");

    assert!(matches!(error, SpeechError::InvalidUtf8));
}
