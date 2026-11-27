use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
};

pub struct GeneratedAudio {
    pub url: String,
    pub ms: u64,
}

pub fn generated_dir() -> PathBuf {
    std::env::temp_dir().join("seedha-tts")
}

pub async fn synthesize(text: &str) -> Option<GeneratedAudio> {
    let text = text.to_string();
    tokio::task::spawn_blocking(move || synthesize_blocking(&text))
        .await
        .ok()
        .flatten()
}

pub fn estimate_ms(text: &str) -> u64 {
    let words = text.split_whitespace().count() as u64;
    (words * 380 + 600).max(900)
}

fn synthesize_blocking(text: &str) -> Option<GeneratedAudio> {
    let piper = std::env::var("PIPER_EXE")
        .unwrap_or_else(|_| r"C:\Users\vikk\piper\piper\piper.exe".to_string());
    let voice = std::env::var("PIPER_VOICE")
        .unwrap_or_else(|_| r"C:\Users\vikk\piper\voices\en_US-danny-low.onnx".to_string());

    if !PathBuf::from(&piper).is_file() || !PathBuf::from(&voice).is_file() {
        return None;
    }

    let dir = generated_dir();
    fs::create_dir_all(&dir).ok()?;
    let file = format!("reply-{}.wav", uuid::Uuid::new_v4());
    let path = dir.join(&file);

    let mut child = Command::new(&piper)
        .arg("--model")
        .arg(&voice)
        .arg("--output_file")
        .arg(&path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    {
        let stdin = child.stdin.as_mut()?;
        stdin.write_all(text.as_bytes()).ok()?;
        stdin.write_all(b"\n").ok()?;
    }

    let status = child.wait().ok()?;
    if !status.success() {
        let _ = fs::remove_file(&path);
        return None;
    }

    let bytes = fs::read(&path).ok()?;
    let ms = wav_duration_ms(&bytes)?;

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
