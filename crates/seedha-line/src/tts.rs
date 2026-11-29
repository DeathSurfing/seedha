//! The line's small TTS client. Recorded clips still win where they fit; a
//! generated IVR menu or a generated barge line uses the same sidecar as the
//! agents.

use std::time::Duration;

use serde_json::json;

const DEFAULT_URL: &str = "http://127.0.0.1:11500";

pub struct Generated {
    pub bytes: Vec<u8>,
    pub ms: u64,
}

pub async fn synthesize(text: &str, voice: &str) -> Option<Generated> {
    if text.trim().is_empty() || audio_disabled() {
        return None;
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .ok()?;
    let url = format!("{}/tts", tts_url().trim_end_matches('/'));
    let response = client
        .post(&url)
        .json(&json!({ "text": spoken_form(text), "voice": voice }))
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let bytes = response.bytes().await.ok()?.to_vec();
    let ms = wav_duration_ms(&bytes)?;
    Some(Generated { bytes, ms })
}

fn audio_disabled() -> bool {
    std::env::var("DEMO_NO_AUDIO").is_ok_and(|value| value.trim() == "1")
}

fn tts_url() -> String {
    std::env::var("TTS_URL")
        .or_else(|_| std::env::var("PIPER_URL"))
        .unwrap_or_else(|_| DEFAULT_URL.to_string())
}

pub fn estimate_ms(text: &str) -> u64 {
    let words = text.split_whitespace().count() as u64;
    (words * 380 + 600).max(900)
}

const DIGIT_WORDS: [&str; 10] = [
    "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
];

fn spoken_form(text: &str) -> String {
    let branded = text
        .replace("CR-3DAY-", "C R, three day, ")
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
            if let Some(value) = digit.to_digit(10) {
                out.push_str(DIGIT_WORDS[value as usize]);
            }
        }
    } else {
        out.push_str(digits);
    }
}

fn wav_duration_ms(bytes: &[u8]) -> Option<u64> {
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
    Some(data_size? * 1000 / u64::from(byte_rate))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reference_is_spoken_digit_by_digit() {
        assert!(spoken_form("AIRTEL-4821").contains("four eight two one"));
        assert!(spoken_form("4821").contains("four eight two one"));
    }
}
