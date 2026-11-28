use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    sync::OnceLock,
    time::Duration,
};

use serde_json::json;

const TTS_DEFAULT_URL: &str = "http://127.0.0.1:11500";
const TTS_TIMEOUT: Duration = Duration::from_secs(180);

/// The tags Orpheus performs as sound. Chatterbox strips them instead. Anything else is left alone.
const EXPRESSION_TAGS: &[&str] = &[
    "sigh", "chuckle", "laugh", "gasp", "cough", "sniffle", "groan", "yawn",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Voice {
    Danny,
    Kathleen,
    Neha,
    Suresh,
}

impl Voice {
    fn default_path(self) -> &'static str {
        match self {
            Self::Danny => r"C:\Users\vikk\piper\voices\en_US-danny-low.onnx",
            Self::Kathleen => r"C:\Users\vikk\piper\voices\en_US-kathleen-low.onnx",
            Self::Neha => r"C:\Users\vikk\piper\voices\en_US-lessac-medium.onnx",
            Self::Suresh => r"C:\Users\vikk\piper\voices\en_GB-alan-low.onnx",
        }
    }

    fn env_key(self) -> &'static str {
        match self {
            Self::Danny => "PIPER_VOICE",
            Self::Kathleen => "PIPER_VOICE_KATHLEEN",
            Self::Neha => "PIPER_VOICE_NEHA",
            Self::Suresh => "PIPER_VOICE_SURESH",
        }
    }

    fn sidecar_voice(self) -> &'static str {
        match self {
            Self::Danny => "dan",
            Self::Kathleen => "tara",
            Self::Neha => "neha",
            Self::Suresh => "suresh",
        }
    }
}

pub struct GeneratedAudio {
    pub url: String,
    pub ms: u64,
}

pub fn generated_dir() -> PathBuf {
    std::env::temp_dir().join("seedha-tts")
}

/// `TTS_URL` points the demo at a sidecar. `ORPHEUS_TTS_URL` is the earlier name
/// and still works for the optional Orpheus mode.
fn tts_url() -> String {
    std::env::var("TTS_URL")
        .or_else(|_| std::env::var("ORPHEUS_TTS_URL"))
        .unwrap_or_else(|_| TTS_DEFAULT_URL.to_string())
}

/// `DEMO_NO_AUDIO=1` is the dev-only text harness. The dialogue still runs and
/// emits text, but no generated line is synthesized.
pub fn audio_disabled() -> bool {
    std::env::var("DEMO_NO_AUDIO").is_ok_and(|value| value.trim() == "1")
}

/// The TTS sidecar first, Piper when it is down or returns something unusable.
pub async fn synthesize(text: &str, voice: Voice) -> Option<GeneratedAudio> {
    if audio_disabled() {
        return None;
    }
    if let Some(audio) = synthesize_sidecar(text, voice).await {
        return Some(audio);
    }

    let text = text.to_string();
    tokio::task::spawn_blocking(move || synthesize_piper(&text, voice))
        .await
        .ok()
        .flatten()
}

fn sidecar_client() -> Option<&'static reqwest::Client> {
    static CLIENT: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    CLIENT
        .get_or_init(|| reqwest::Client::builder().timeout(TTS_TIMEOUT).build().ok())
        .as_ref()
}

async fn synthesize_sidecar(text: &str, voice: Voice) -> Option<GeneratedAudio> {
    let base = tts_url();
    let url = format!("{}/tts", base.trim_end_matches('/'));
    let client = sidecar_client()?;
    let spoken = spoken_form(text);
    let voice_name = voice.sidecar_voice();

    let response = match client
        .post(&url)
        .json(&json!({ "text": spoken, "voice": voice_name }))
        .send()
        .await
    {
        Ok(response) => response,
        Err(error) => {
            tracing::warn!(%error, %url, "tts sidecar unreachable, falling back to piper");
            return None;
        }
    };

    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        tracing::warn!(%status, %body, %url, "tts sidecar rejected the request, falling back to piper");
        return None;
    }

    let bytes = match response.bytes().await {
        Ok(bytes) => bytes,
        Err(error) => {
            tracing::warn!(%error, "cannot read the sidecar wav, falling back to piper");
            return None;
        }
    };

    let Some(ms) = wav_duration_ms(&bytes).filter(|ms| *ms > 0) else {
        tracing::warn!("the sidecar returned an invalid wav, falling back to piper");
        return None;
    };

    let dir = generated_dir();
    fs::create_dir_all(&dir).ok()?;
    let file = format!("reply-{}.wav", uuid::Uuid::new_v4());
    if let Err(error) = fs::write(dir.join(&file), &bytes) {
        tracing::warn!(%error, "cannot write the sidecar wav, falling back to piper");
        return None;
    }

    tracing::info!(voice = voice_name, ms, "sidecar tts");
    Some(GeneratedAudio {
        url: format!("/audio/generated/{file}"),
        ms,
    })
}

pub fn strip_expression_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;

    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('>') else {
            out.push_str(&rest[start..]);
            return normalize_space(&out);
        };
        let name = &after[..end];
        if !EXPRESSION_TAGS
            .iter()
            .any(|tag| name.eq_ignore_ascii_case(tag))
        {
            out.push_str(&rest[start..start + end + 2]);
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);

    normalize_space(&out)
}

fn normalize_space(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn estimate_ms(text: &str) -> u64 {
    let words = text.split_whitespace().count() as u64;
    (words * 380 + 600).max(900)
}

pub fn spoken_form(text: &str) -> String {
    let branded = text
        .replace("AIRTEL-", "Airtel, ")
        .replace("Airtel-", "Airtel, ")
        .replace("airtel-", "Airtel, ");

    let mut out = String::with_capacity(branded.len() + 16);
    let mut digits = String::new();

    for ch in branded.chars() {
        if ch.is_ascii_digit() {
            digits.push(ch);
            continue;
        }

        flush_digits(&mut out, &digits);
        digits.clear();
        out.push(ch);
    }
    flush_digits(&mut out, &digits);

    out
}

fn flush_digits(out: &mut String, digits: &str) {
    if digits.len() >= 4 {
        for (index, digit) in digits.chars().enumerate() {
            if index > 0 {
                out.push(' ');
            }
            out.push(digit);
        }
    } else {
        out.push_str(digits);
    }
}

fn synthesize_piper(text: &str, voice: Voice) -> Option<GeneratedAudio> {
    let piper = std::env::var("PIPER_EXE")
        .unwrap_or_else(|_| r"C:\Users\vikk\piper\piper\piper.exe".to_string());
    let voice_path =
        std::env::var(voice.env_key()).unwrap_or_else(|_| voice.default_path().to_string());

    if !PathBuf::from(&piper).is_file() || !PathBuf::from(&voice_path).is_file() {
        return None;
    }

    let dir = generated_dir();
    fs::create_dir_all(&dir).ok()?;
    let file = format!("reply-{}.wav", uuid::Uuid::new_v4());
    let path = dir.join(&file);
    // Piper cannot perform the tags, so it speaks the cleaned line instead of the tag names.
    let spoken = spoken_form(&strip_expression_tags(text));

    let mut child = Command::new(&piper)
        .arg("--model")
        .arg(&voice_path)
        .arg("--output_file")
        .arg(&path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    {
        let stdin = child.stdin.as_mut()?;
        stdin.write_all(spoken.as_bytes()).ok()?;
        stdin.write_all(b"\n").ok()?;
    }

    let status = child.wait().ok()?;
    if !status.success() {
        let _ = fs::remove_file(&path);
        return None;
    }

    let bytes = fs::read(&path).ok()?;
    let ms = wav_duration_ms(&bytes)?;

    tracing::info!(voice = ?voice, ms, "piper tts");
    Some(GeneratedAudio {
        url: format!("/audio/generated/{file}"),
        ms,
    })
}

pub fn wav_duration_ms(bytes: &[u8]) -> Option<u64> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }

    let mut offset = 12;
    let mut byte_rate = None;
    let mut data_size = None;

    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().ok()?) as usize;
        let start = offset + 8;
        let end = start.checked_add(size)?;
        if end > bytes.len() {
            break;
        }

        if id == b"fmt " && size >= 12 {
            byte_rate = Some(u32::from_le_bytes(
                bytes[start + 8..start + 12].try_into().ok()?,
            ));
        } else if id == b"data" {
            data_size = Some(size as u64);
        }

        offset = end + (size & 1);
    }

    let byte_rate = byte_rate?;
    if byte_rate == 0 {
        return None;
    }

    Some(data_size? * 1000 / byte_rate as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_digit_runs_are_spoken_one_by_one() {
        assert_eq!(
            spoken_form("The registered mobile number is 98123 45678."),
            "The registered mobile number is 9 8 1 2 3 4 5 6 7 8."
        );
        assert_eq!(
            spoken_form("The complaint id is AIRTEL-4821."),
            "The complaint id is Airtel, 4 8 2 1."
        );
        assert_eq!(
            spoken_form("The engineer will visit on 29 November at 10 am."),
            "The engineer will visit on 29 November at 10 am."
        );
        assert_eq!(
            spoken_form("The credit is 1000 rupees."),
            "The credit is 1 0 0 0 rupees."
        );
    }

    #[test]
    fn expression_tags_survive_spoken_form_and_leave_the_transcript() {
        let spoken = spoken_form("The complaint id is AIRTEL-4821. <sigh> I can help with that.");
        assert_eq!(
            spoken,
            "The complaint id is Airtel, 4 8 2 1. <sigh> I can help with that."
        );
        assert_eq!(
            strip_expression_tags(&spoken),
            "The complaint id is Airtel, 4 8 2 1. I can help with that."
        );
    }

    #[test]
    fn strip_expression_tags_is_case_insensitive_and_keeps_other_angles() {
        assert_eq!(
            strip_expression_tags("<SIGH> I can help. <Chuckle> Thanks for that."),
            "I can help. Thanks for that."
        );
        assert_eq!(
            strip_expression_tags("Use <b>bold</b> and <sighs> stays."),
            "Use <b>bold</b> and <sighs> stays."
        );
        assert_eq!(
            strip_expression_tags("A < b and no close"),
            "A < b and no close"
        );
    }

    #[test]
    fn each_voice_has_its_own_sidecar_name_and_env_key() {
        let voices = [Voice::Danny, Voice::Kathleen, Voice::Neha, Voice::Suresh];
        let names: Vec<&str> = voices.iter().map(|voice| voice.sidecar_voice()).collect();
        let keys: Vec<&str> = voices.iter().map(|voice| voice.env_key()).collect();

        assert_eq!(names, ["dan", "tara", "neha", "suresh"]);
        assert_eq!(
            keys,
            [
                "PIPER_VOICE",
                "PIPER_VOICE_KATHLEEN",
                "PIPER_VOICE_NEHA",
                "PIPER_VOICE_SURESH"
            ]
        );
    }

    #[test]
    fn wav_duration_comes_from_the_header() {
        let data_size = 64_000u32;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_size).to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&16_000u32.to_le_bytes());
        bytes.extend_from_slice(&32_000u32.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_size.to_le_bytes());
        bytes.resize(bytes.len() + data_size as usize, 0);

        assert_eq!(wav_duration_ms(&bytes), Some(2000));
        assert_eq!(wav_duration_ms(b"not a wav"), None);
    }
}
