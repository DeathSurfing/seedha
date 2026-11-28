use nnnoiseless::DenoiseState;

use super::pcm;
use super::{AudioChunk, AudioEncoding};

const INPUT_RATE: u32 = 8_000;
const RNNOISE_RATE: u32 = 48_000;
const UPSAMPLE: usize = (RNNOISE_RATE / INPUT_RATE) as usize;
const FRAME: usize = DenoiseState::FRAME_SIZE;
const TAPS: usize = 191;
const CUTOFF_HZ: f32 = 3_400.0;
const DELAY: usize = (TAPS - 1) / 2;
const SPEECH_FLOOR: f32 = 0.5;

/// The denoised speech and music levels for one inbound audio chunk. `speech`
/// comes from the RNNoise VAD, not from an energy gate. A VAD probability below
/// 0.5 is treated as no speech, so loud call-center noise cannot look like a
/// person.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Activity {
    pub speech: f32,
    pub music: f32,
}

/// Removes far-end background noise before transcription and turn
/// classification. Text chunks and non-telephone audio pass through untouched.
pub struct Denoiser {
    state: Box<DenoiseState<'static>>,
    taps: Vec<f32>,
}

impl Denoiser {
    pub fn new() -> Self {
        Self {
            state: DenoiseState::new(),
            taps: lowpass_taps(),
        }
    }

    pub fn process(&mut self, chunk: AudioChunk) -> (AudioChunk, Activity) {
        let input = Activity {
            speech: chunk.speech,
            music: chunk.music,
        };

        let Some(samples) = decode(&chunk) else {
            return (chunk, input);
        };

        let (denoised, speech) = self.denoise(&samples);
        let encoding = match chunk.encoding {
            AudioEncoding::Wav => AudioEncoding::Wav,
            AudioEncoding::Pcm16Le | AudioEncoding::Mulaw8 => AudioEncoding::Pcm16Le,
            AudioEncoding::Text => return (chunk, input),
        };
        let bytes = match encoding {
            AudioEncoding::Wav => pcm::pcm16_wav(
                &pcm::encode_pcm16_le(&denoised),
                chunk.sample_rate,
                chunk.channels,
            ),
            _ => pcm::encode_pcm16_le(&denoised),
        };

        (
            AudioChunk {
                bytes,
                sample_rate: chunk.sample_rate,
                channels: chunk.channels,
                encoding,
                at_ms: chunk.at_ms,
                speech,
                music: chunk.music,
            },
            Activity {
                speech,
                music: chunk.music,
            },
        )
    }

    /// Each chunk is filtered independently. Delay compensation keeps the
    /// output aligned with the input, at the cost of a short filter edge at
    /// each chunk boundary.
    fn denoise(&mut self, samples: &[i16]) -> (Vec<i16>, f32) {
        if samples.is_empty() {
            return (Vec::new(), 0.0);
        }

        let input: Vec<f32> = samples.iter().map(|&sample| f32::from(sample)).collect();
        let upsampled = self.upsample(&input);
        let padded_len = upsampled.len().div_ceil(FRAME) * FRAME;
        let mut padded = upsampled;
        padded.resize(padded_len, 0.0);

        let mut processed = Vec::with_capacity(padded_len);
        let mut probabilities = Vec::with_capacity(padded_len / FRAME);
        for frame in padded.chunks_exact(FRAME) {
            let mut output = [0.0f32; FRAME];
            let speech = self.state.process_frame(&mut output, frame);
            probabilities.push(speech);
            processed.extend_from_slice(&output);
        }

        let downsampled = self.downsample(&processed, samples.len());
        let output = downsampled
            .into_iter()
            .map(|sample| sample.round().clamp(-32_768.0, 32_767.0) as i16)
            .collect();
        let speech = percentile(&probabilities, 0.9);
        let speech = if speech < SPEECH_FLOOR { 0.0 } else { speech };

        (output, speech)
    }

    /// Interpolates 8 kHz to 48 kHz. Zero stuffing loses a factor of six of
    /// amplitude, so the filtered result is scaled back up by six.
    fn upsample(&self, input: &[f32]) -> Vec<f32> {
        let mut output = vec![0.0; input.len() * UPSAMPLE];

        for (index, sample) in output.iter_mut().enumerate() {
            let center = index as isize + DELAY as isize;
            let lowest = center - (TAPS as isize - 1);
            let first = if lowest <= 0 { 0 } else { (lowest + 5) / 6 };
            let last = center / 6;

            let mut sum = 0.0;
            for k in first..=last {
                let tap = (center - 6 * k) as usize;
                let Some(&value) = input.get(k as usize) else {
                    break;
                };
                sum += self.taps[tap] * value;
            }

            *sample = sum * 6.0;
        }

        output
    }

    fn downsample(&self, input: &[f32], samples: usize) -> Vec<f32> {
        let mut output = vec![0.0; samples];

        for (index, sample) in output.iter_mut().enumerate() {
            let center = index * UPSAMPLE + DELAY;
            let mut sum = 0.0;

            for (tap, coefficient) in self.taps.iter().enumerate() {
                let Some(position) = center.checked_sub(tap) else {
                    break;
                };
                let Some(&value) = input.get(position) else {
                    continue;
                };
                sum += coefficient * value;
            }

            *sample = sum;
        }

        output
    }
}

impl Default for Denoiser {
    fn default() -> Self {
        Self::new()
    }
}

fn decode(chunk: &AudioChunk) -> Option<Vec<i16>> {
    if chunk.sample_rate != INPUT_RATE || chunk.channels != 1 {
        return None;
    }

    match chunk.encoding {
        AudioEncoding::Text => None,
        AudioEncoding::Wav => pcm::parse_wav_pcm16(&chunk.bytes).map(|wav| wav.samples),
        AudioEncoding::Pcm16Le => Some(pcm::decode_pcm16_le(&chunk.bytes)),
        AudioEncoding::Mulaw8 => Some(pcm::decode_mulaw(&chunk.bytes)),
    }
}

fn percentile(values: &[f32], fraction: f32) -> f32 {
    if values.is_empty() {
        return 0.0;
    }

    let mut sorted = values.to_vec();
    sorted.sort_by(f32::total_cmp);
    let index = ((sorted.len() - 1) as f32 * fraction).round() as usize;

    sorted[index].clamp(0.0, 1.0)
}

fn lowpass_taps() -> Vec<f32> {
    let delay = (TAPS - 1) as f32 / 2.0;
    let cutoff = CUTOFF_HZ / RNNOISE_RATE as f32;

    let mut taps: Vec<f32> = (0..TAPS)
        .map(|index| {
            let n = index as f32 - delay;
            let angle = 2.0 * std::f32::consts::PI * cutoff * n;
            let sinc = if n == 0.0 { 1.0 } else { angle.sin() / angle };
            let window =
                0.54 - 0.46 * (2.0 * std::f32::consts::PI * index as f32 / (TAPS - 1) as f32).cos();
            2.0 * cutoff * sinc * window
        })
        .collect();

    let gain: f32 = taps.iter().sum();
    for tap in &mut taps {
        *tap /= gain;
    }

    taps
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(encoding: AudioEncoding, samples: &[i16]) -> AudioChunk {
        AudioChunk {
            bytes: pcm::encode_pcm16_le(samples),
            sample_rate: 8_000,
            channels: 1,
            encoding,
            at_ms: 40,
            speech: 0.9,
            music: 0.2,
        }
    }

    #[test]
    fn text_passes_through_with_its_levels() {
        let mut denoiser = Denoiser::new();
        let mut input = chunk(AudioEncoding::Text, &[]);
        input.bytes = b"hello".to_vec();
        input.speech = 0.73;
        input.music = 0.12;

        let (output, activity) = denoiser.process(input.clone());

        assert_eq!(output, input);
        assert_eq!(
            activity,
            Activity {
                speech: 0.73,
                music: 0.12,
            }
        );
    }

    #[test]
    fn empty_and_tiny_chunks_do_not_panic() {
        let mut denoiser = Denoiser::new();

        let (empty, activity) = denoiser.process(chunk(AudioEncoding::Pcm16Le, &[]));
        assert!(empty.bytes.is_empty());
        assert_eq!(activity.speech, 0.0);

        let (tiny, _) = denoiser.process(chunk(AudioEncoding::Pcm16Le, &[1_000]));
        assert_eq!(tiny.bytes.len(), 2);
    }

    #[test]
    fn a_foreign_rate_passes_through() {
        let mut denoiser = Denoiser::new();
        let mut input = chunk(AudioEncoding::Pcm16Le, &[1, 2, 3, 4]);
        input.sample_rate = 16_000;

        let (output, activity) = denoiser.process(input.clone());

        assert_eq!(output, input);
        assert_eq!(activity.speech, 0.9);
    }
}
