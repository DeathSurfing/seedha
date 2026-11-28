//! WAV decode, 16 kHz resample, and speech-boundary smoothing for the line.

#[derive(Debug, Clone, PartialEq)]
pub struct Wav {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

pub const FRAME_MS: u64 = 20;
pub const CHUNK_MS: u64 = 100;
pub const CHUNK_SAMPLES_16K: usize = 1_600;

pub fn read_wav(bytes: &[u8]) -> Result<Wav, String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a RIFF/WAVE file".into());
    }

    let mut offset = 12;
    let mut format = None;
    let mut channels = None;
    let mut sample_rate = None;
    let mut bits = None;
    let mut data = None;

    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes(
            bytes[offset + 4..offset + 8]
                .try_into()
                .map_err(|_| "bad chunk size")?,
        ) as usize;
        let start = offset + 8;
        let end = start.checked_add(size).ok_or("chunk overflows")?;
        if end > bytes.len() {
            break;
        }

        if id == b"fmt " && size >= 16 {
            format = Some(u16::from_le_bytes(
                bytes[start..start + 2].try_into().map_err(|_| "bad fmt")?,
            ));
            channels = Some(u16::from_le_bytes(
                bytes[start + 2..start + 4]
                    .try_into()
                    .map_err(|_| "bad channels")?,
            ));
            sample_rate = Some(u32::from_le_bytes(
                bytes[start + 4..start + 8]
                    .try_into()
                    .map_err(|_| "bad rate")?,
            ));
            bits = Some(u16::from_le_bytes(
                bytes[start + 14..start + 16]
                    .try_into()
                    .map_err(|_| "bad bits")?,
            ));
        } else if id == b"data" {
            data = Some(&bytes[start..end]);
        }

        offset = end + (size & 1);
    }

    let format = format.ok_or("no fmt chunk")?;
    let channels = channels.ok_or("no channel count")?;
    let sample_rate = sample_rate.ok_or("no sample rate")?;
    let bits = bits.ok_or("no bit depth")?;
    let data = data.ok_or("no data chunk")?;
    if channels == 0 {
        return Err("zero channels".into());
    }

    let samples = match (format, bits) {
        (1, 16) => data
            .chunks_exact(2)
            .map(|pair| i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32_768.0)
            .collect(),
        (1, 8) => data
            .iter()
            .map(|byte| (f32::from(*byte) - 128.0) / 128.0)
            .collect(),
        (other_format, other_bits) => {
            return Err(format!(
                "unsupported wav format {other_format} with {other_bits} bits"
            ))
        }
    };

    Ok(Wav {
        sample_rate,
        channels,
        samples,
    })
}

pub fn to_mono_16k(wav: &Wav) -> Vec<f32> {
    let mono: Vec<f32> = if wav.channels == 1 {
        wav.samples.clone()
    } else {
        wav.samples
            .chunks_exact(wav.channels as usize)
            .map(|frame| frame.iter().sum::<f32>() / f32::from(wav.channels))
            .collect()
    };

    if wav.sample_rate == 16_000 {
        return mono;
    }

    let ratio = wav.sample_rate as f64 / 16_000.0;
    let out_len = ((mono.len() as f64) / ratio).round() as usize;
    let mut out = Vec::with_capacity(out_len);
    for index in 0..out_len {
        let position = index as f64 * ratio;
        let left = position.floor() as usize;
        let fraction = (position - left as f64) as f32;
        let a = mono.get(left).copied().unwrap_or(0.0);
        let b = mono.get(left + 1).copied().unwrap_or(a);
        out.push(a + (b - a) * fraction);
    }
    out
}

pub fn pcm16(samples: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 2);
    for sample in samples {
        let value = (sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

pub fn duration_ms_16k(samples: usize) -> u64 {
    (samples as u64 * 1_000) / 16_000
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpeechSegment {
    pub start_ms: u64,
    pub end_ms: u64,
}

/// Merges speech frames into segments, drops runs shorter than `min_speech_ms`,
/// and bridges silences shorter than `min_silence_ms`. The same rules run in
/// `tools/system1/eval.py`.
pub fn speech_segments(
    frames: &[(u64, f32)],
    threshold: f32,
    min_speech_ms: u64,
    min_silence_ms: u64,
) -> Vec<SpeechSegment> {
    let mut intervals: Vec<SpeechSegment> = Vec::new();
    let mut open: Option<u64> = None;

    for (t_ms, speech) in frames {
        if *speech >= threshold {
            open.get_or_insert(*t_ms);
        } else if let Some(start) = open.take() {
            intervals.push(SpeechSegment {
                start_ms: start,
                end_ms: *t_ms,
            });
        }
    }
    if let Some(start) = open {
        if let Some((last, _)) = frames.last() {
            intervals.push(SpeechSegment {
                start_ms: start,
                end_ms: last.saturating_add(FRAME_MS),
            });
        }
    }

    let mut merged: Vec<SpeechSegment> = Vec::new();
    for interval in intervals {
        if let Some(last) = merged.last_mut() {
            if interval.start_ms.saturating_sub(last.end_ms) < min_silence_ms {
                last.end_ms = interval.end_ms;
                continue;
            }
        }
        merged.push(interval);
    }

    merged
        .into_iter()
        .filter(|segment| segment.end_ms.saturating_sub(segment.start_ms) >= min_speech_ms)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav_bytes(sample_rate: u32, samples: &[i16]) -> Vec<u8> {
        let data_size = (samples.len() * 2) as u32;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_size).to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_size.to_le_bytes());
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn reads_pcm16_and_reports_duration() {
        let bytes = wav_bytes(16_000, &[0, 16_384, -16_384, 0]);
        let wav = read_wav(&bytes).expect("wav");
        assert_eq!(wav.sample_rate, 16_000);
        assert_eq!(wav.channels, 1);
        assert_eq!(wav.samples.len(), 4);
    }

    #[test]
    fn resamples_to_16k() {
        let bytes = wav_bytes(8_000, &vec![1_000; 8_000]);
        let wav = read_wav(&bytes).expect("wav");
        let mono = to_mono_16k(&wav);
        assert!((mono.len() as i64 - 16_000).abs() <= 1);
    }

    #[test]
    fn speech_segments_merge_short_gaps_and_drop_blips() {
        let frames = vec![
            (0, 0.0),
            (20, 0.9),
            (40, 0.9),
            (60, 0.1),
            (80, 0.9),
            (100, 0.0),
        ];
        let segments = speech_segments(&frames, 0.5, 60, 100);
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].start_ms, 20);
        assert_eq!(segments[0].end_ms, 100);
    }

    #[test]
    fn a_single_frame_blip_is_dropped() {
        let frames = vec![(0, 0.0), (20, 0.9), (40, 0.0)];
        assert!(speech_segments(&frames, 0.5, 60, 100).is_empty());
    }
}
