use std::fs;
use std::path::PathBuf;

use seedha_adapters::telephony::pcm::{parse_wav_pcm16, WAV_HEADER_BYTES};
use seedha_adapters::telephony::{Activity, AudioChunk, AudioEncoding, Denoiser};

const INPUT_RATE: u32 = 8_000;

fn asset(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("assets/audio")
        .join(name)
}

fn clean_clip() -> Vec<i16> {
    let bytes = fs::read(asset("ivr-root.wav")).expect("the fixed IVR asset is in the repo");
    let wav = parse_wav_pcm16(&bytes).expect("the IVR asset is 8 kHz mono PCM16");

    wav.samples
}

/// A deterministic uniform noise source scaled to the requested RMS.
fn noise(len: usize, rms: f64, seed: u64) -> Vec<f64> {
    let mut state = seed;
    let amplitude = rms * 3.0f64.sqrt();
    let mut values = Vec::with_capacity(len);

    for _ in 0..len {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let unit = (state >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0;
        values.push(unit * amplitude);
    }

    values
}

fn noisy(clean: &[i16], snr_db: f64, seed: u64) -> Vec<i16> {
    let speech_rms = rms(clean);
    let noise_rms = speech_rms / 10.0f64.powf(snr_db / 20.0);
    let noise = noise(clean.len(), noise_rms, seed);

    clean
        .iter()
        .zip(noise)
        .map(|(&sample, noise)| {
            (f64::from(sample) + noise)
                .round()
                .clamp(-32_768.0, 32_767.0) as i16
        })
        .collect()
}

fn rms(samples: &[i16]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }

    let power: f64 = samples
        .iter()
        .map(|&sample| f64::from(sample) * f64::from(sample))
        .sum();
    (power / samples.len() as f64).sqrt()
}

fn frame_rms(samples: &[i16]) -> Vec<f64> {
    samples.chunks_exact(80).map(rms).collect()
}

fn frame_db(samples: &[i16], clean: &[i16], quiet: bool) -> f64 {
    let clean = frame_rms(clean);
    let powers: Vec<f64> = frame_rms(samples)
        .into_iter()
        .zip(clean)
        .filter(|(_, clean)| {
            if quiet {
                *clean < 1_000.0
            } else {
                *clean > 4_000.0
            }
        })
        .map(|(frame, _)| frame * frame)
        .collect();

    assert!(!powers.is_empty(), "the selector must match some frames");
    10.0 * (powers.iter().sum::<f64>() / powers.len() as f64).log10()
}

fn pcm_chunk(samples: &[i16], at_ms: u64) -> AudioChunk {
    AudioChunk {
        bytes: samples
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect(),
        sample_rate: INPUT_RATE,
        channels: 1,
        encoding: AudioEncoding::Pcm16Le,
        at_ms,
        speech: 1.0,
        music: 0.0,
    }
}

fn samples(chunk: &AudioChunk) -> Vec<i16> {
    chunk
        .bytes
        .chunks_exact(2)
        .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
        .collect()
}

#[test]
fn white_noise_falls_and_speech_survives_on_the_fixed_ivr() {
    let clean = clean_clip();
    let noisy = noisy(&clean, 5.0, 0x5eed_1234_abcd_9876);
    let mut denoiser = Denoiser::new();

    let (out, activity) = denoiser.process(pcm_chunk(&noisy, 1_200));
    let cleaned = samples(&out);

    let noisy_floor = frame_db(&noisy, &clean, true);
    let cleaned_floor = frame_db(&cleaned, &clean, true);
    let noisy_speech = frame_db(&noisy, &clean, false);
    let cleaned_speech = frame_db(&cleaned, &clean, false);

    println!(
        "noise floor {noisy_floor:.2} dB -> {cleaned_floor:.2} dB ({:.2} dB drop)",
        noisy_floor - cleaned_floor
    );
    println!(
        "speech RMS {noisy_speech:.2} dB -> {cleaned_speech:.2} dB ({:.2} dB drop)",
        noisy_speech - cleaned_speech
    );
    println!("whole-clip VAD p90 {:.3}", activity.speech);

    assert_eq!(cleaned.len(), clean.len());
    assert_eq!(out.sample_rate, INPUT_RATE);
    assert_eq!(out.channels, 1);
    assert_eq!(out.encoding, AudioEncoding::Pcm16Le);
    assert_eq!(out.at_ms, 1_200);
    assert_eq!(activity.music, 0.0);
    assert_eq!(activity.speech, out.speech);
    assert!(
        noisy_floor - cleaned_floor >= 8.0,
        "the noise floor must fall at least 8 dB, fell {:.2} dB",
        noisy_floor - cleaned_floor
    );
    assert!(
        noisy_speech - cleaned_speech <= 4.0,
        "speech may lose at most 4 dB, lost {:.2} dB",
        noisy_speech - cleaned_speech
    );
}

#[test]
fn the_vad_separates_a_noisy_utterance_from_plain_noise() {
    let clean = clean_clip();
    let start = 7 * INPUT_RATE as usize;
    let speech = &clean[start..start + 2 * INPUT_RATE as usize];
    let speech = noisy(speech, 5.0, 42);
    let only_noise: Vec<i16> = noise(INPUT_RATE as usize, 300.0, 7)
        .into_iter()
        .map(|sample| sample.round() as i16)
        .collect();
    let loud_noise: Vec<i16> = noise(INPUT_RATE as usize, 3_000.0, 7)
        .into_iter()
        .map(|sample| sample.round() as i16)
        .collect();
    let mut denoiser = Denoiser::new();
    let mut loud_denoiser = Denoiser::new();

    let (_, speech_activity): (AudioChunk, Activity) = denoiser.process(pcm_chunk(&speech, 0));
    let (_, noise_activity) = denoiser.process(pcm_chunk(&only_noise, 0));
    let (_, loud_activity) = loud_denoiser.process(pcm_chunk(&loud_noise, 0));

    println!(
        "VAD noisy speech {:.3}, quiet noise {:.3}, loud noise {:.3}",
        speech_activity.speech, noise_activity.speech, loud_activity.speech
    );

    assert!(
        speech_activity.speech > 0.6,
        "noisy speech VAD was {:.3}",
        speech_activity.speech
    );
    assert!(
        noise_activity.speech < 0.2,
        "quiet noise-only VAD was {:.3}",
        noise_activity.speech
    );
    assert!(
        loud_activity.speech < 0.2,
        "loud noise-only VAD was {:.3}",
        loud_activity.speech
    );
}

#[test]
fn text_survives_byte_for_byte_with_its_levels() {
    let mut denoiser = Denoiser::new();
    let input = AudioChunk {
        bytes: b"Yes, speaking. How can I help?".to_vec(),
        sample_rate: INPUT_RATE,
        channels: 1,
        encoding: AudioEncoding::Text,
        at_ms: 89_500,
        speech: 0.91,
        music: 0.04,
    };

    let (output, activity) = denoiser.process(input.clone());

    assert_eq!(output, input);
    assert_eq!(
        activity,
        Activity {
            speech: 0.91,
            music: 0.04,
        }
    );
}

#[test]
fn a_valid_wav_is_denoised_and_rebuilt() {
    let clean = clean_clip();
    let noisy = noisy(&clean[..INPUT_RATE as usize], 5.0, 11);
    let pcm = pcm_chunk(&noisy, 500);
    let mut denoiser = Denoiser::new();

    let (output, _) = denoiser.process(AudioChunk {
        bytes: pcm.wav_bytes(),
        encoding: AudioEncoding::Wav,
        ..pcm
    });

    assert_eq!(output.encoding, AudioEncoding::Wav);
    assert_eq!(output.sample_rate, INPUT_RATE);
    assert_eq!(output.channels, 1);
    assert_eq!(output.at_ms, 500);
    let wav = parse_wav_pcm16(&output.bytes).expect("a rebuilt WAV");
    assert_eq!(wav.samples.len(), INPUT_RATE as usize);
    assert!(rms(&wav.samples) < rms(&noisy));
}

#[test]
fn a_fake_riff_passes_through_unchanged() {
    let mut denoiser = Denoiser::new();
    let input = AudioChunk {
        bytes: vec![0x52, 0x49, 0x46, 0x46],
        sample_rate: INPUT_RATE,
        channels: 1,
        encoding: AudioEncoding::Wav,
        at_ms: 120,
        speech: 0.93,
        music: 0.02,
    };

    let (output, activity) = denoiser.process(input.clone());

    assert_eq!(output, input);
    assert_eq!(activity.speech, 0.93);
}

#[test]
fn empty_and_one_sample_chunks_do_not_panic() {
    let mut denoiser = Denoiser::new();

    let (empty, activity) = denoiser.process(pcm_chunk(&[], 0));
    assert!(empty.bytes.is_empty());
    assert_eq!(empty.at_ms, 0);
    assert_eq!(activity.speech, 0.0);

    let (one, _) = denoiser.process(pcm_chunk(&[1_234], 10));
    assert_eq!(one.bytes.len(), 2);
    assert_eq!(one.at_ms, 10);
}

#[test]
fn mulaw_becomes_pcm_with_a_valid_wav() {
    let mut denoiser = Denoiser::new();
    let input = AudioChunk {
        bytes: vec![0xff; 800],
        sample_rate: INPUT_RATE,
        channels: 1,
        encoding: AudioEncoding::Mulaw8,
        at_ms: 250,
        speech: 0.5,
        music: 0.1,
    };

    let (output, activity) = denoiser.process(input);

    assert_eq!(output.encoding, AudioEncoding::Pcm16Le);
    assert_eq!(output.bytes.len(), 1_600);
    assert_eq!(output.at_ms, 250);
    assert_eq!(activity.music, 0.1);

    let wav = output.wav_bytes();
    assert_eq!(wav.len(), WAV_HEADER_BYTES + 1_600);
    assert_eq!(&wav[..4], b"RIFF");
    let parsed = parse_wav_pcm16(&wav).expect("a WAV built from mu-law PCM");
    assert_eq!(parsed.samples.len(), 800);
}
