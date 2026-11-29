use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};

use serde_json::json;

const TTS_DEFAULT_URL: &str = "http://127.0.0.1:11500";
const TTS_TIMEOUT: Duration = Duration::from_secs(180);

pub struct Generated {
    pub bytes: Vec<u8>,
    pub ms: u64,
}

pub async fn synthesize(text: &str, voice: &str) -> Option<Generated> {
    if audio_disabled() {
        return None;
    }
    if let Some(audio) = synthesize_sidecar(text, voice).await {
        return Some(audio);
    }
    let text = text.to_string();
    let voice = voice.to_string();
    tokio::task::spawn_blocking(move || synthesize_piper(&text, &voice))
        .await
        .ok()
        .flatten()
}

fn audio_disabled() -> bool {
    std::env::var("DEMO_NO_AUDIO").is_ok_and(|value| value.trim() == "1")
}

fn tts_url() -> String {
    std::env::var("TTS_URL")
        .or_else(|_| std::env::var("ORPHEUS_TTS_URL"))
        .unwrap_or_else(|_| TTS_DEFAULT_URL.to_string())
}

async fn synthesize_sidecar(text: &str, voice: &str) -> Option<Generated> {
    let client = reqwest::Client::builder()
        .timeout(TTS_TIMEOUT)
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

fn synthesize_piper(text: &str, voice: &str) -> Option<Generated> {
    let piper = std::env::var("PIPER_EXE")
        .unwrap_or_else(|_| r"C:\Users\vikk\piper\piper\piper.exe".to_string());
    let voice_path = piper_voice(voice)?;
    if !PathBuf::from(&piper).is_file() || !PathBuf::from(&voice_path).is_file() {
        return None;
    }

    let dir = std::env::temp_dir().join("seedha-tts");
    fs::create_dir_all(&dir).ok()?;
    let file = format!("reply-{}.wav", uuid::Uuid::new_v4());
    let path = dir.join(&file);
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
    if !child.wait().ok()?.success() {
        let _ = fs::remove_file(&path);
        return None;
    }
    let bytes = fs::read(&path).ok()?;
    let _ = fs::remove_file(&path);
    let ms = wav_duration_ms(&bytes)?;
    Some(Generated { bytes, ms })
}

fn piper_voice(voice: &str) -> Option<String> {
    let (key, default) = match voice {
        "neha" => (
            "PIPER_VOICE_NEHA",
            r"C:\Users\vikk\piper\voices\en_US-lessac-medium.onnx",
        ),
        "suresh" => (
            "PIPER_VOICE_SURESH",
            r"C:\Users\vikk\piper\voices\en_GB-alan-low.onnx",
        ),
        "priya" => (
            "PIPER_VOICE_KATHLEEN",
            r"C:\Users\vikk\piper\voices\en_US-kathleen-low.onnx",
        ),
        _ => (
            "PIPER_VOICE",
            r"C:\Users\vikk\piper\voices\en_US-danny-low.onnx",
        ),
    };
    Some(std::env::var(key).unwrap_or_else(|_| default.to_string()))
}

const EXPRESSION_TAGS: &[&str] = &[
    "sigh", "chuckle", "laugh", "gasp", "cough", "sniffle", "groan", "yawn",
];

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

const DIGIT_WORDS: [&str; 10] = [
    "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
];

pub fn spoken_form(text: &str) -> String {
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
    if digits.len() == 4 {
        if let Some(year) = year_words(digits) {
            out.push_str(&year);
            return;
        }
    }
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

fn year_words(digits: &str) -> Option<String> {
    let year: u32 = digits.parse().ok()?;
    if !(1900..=2099).contains(&year) {
        return None;
    }
    let high = year / 100;
    let low = year % 100;
    let high_word = match high {
        19 => "nineteen",
        20 => "twenty",
        _ => return None,
    };
    if low == 0 {
        return Some(format!("{high_word} hundred"));
    }
    if low < 10 {
        return Some(format!("{high_word} oh {}", DIGIT_WORDS[low as usize]));
    }
    let tens = [
        "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ];
    let ten = (low / 10) as usize;
    let one = (low % 10) as usize;
    if one == 0 {
        Some(format!("{high_word} {}", tens[ten]))
    } else {
        Some(format!("{high_word} {}-{}", tens[ten], DIGIT_WORDS[one]))
    }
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
    fn ids_are_spoken_as_words() {
        assert_eq!(
            spoken_form("The complaint ID is AIRTEL-4821."),
            "The complaint ID is Airtel, four eight two one."
        );
        assert_eq!(
            spoken_form("The credit reference is CR-3DAY-4821."),
            "The credit reference is C R, three day, four eight two one."
        );
        assert_eq!(
            spoken_form("Visit on 29 November 2026."),
            "Visit on 29 November twenty twenty-six."
        );
        assert_eq!(
            spoken_form("9812345678"),
            "nine eight one two three four five six seven eight"
        );
    }
}
