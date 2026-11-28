use super::{AudioChunk, AudioEncoding};

pub const WAV_HEADER_BYTES: usize = 44;

/// A PCM16 WAV that the denoiser can process. `parse_wav_pcm16` accepts only
/// 8 kHz mono 16-bit PCM, which is the only shape the telephone path emits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WavPcm {
    pub sample_rate: u32,
    pub channels: u8,
    pub samples: Vec<i16>,
}

pub fn decode_pcm16_le(bytes: &[u8]) -> Vec<i16> {
    bytes
        .chunks_exact(2)
        .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
        .collect()
}

pub fn encode_pcm16_le(samples: &[i16]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(samples.len() * 2);
    for sample in samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    bytes
}

/// Decodes G.711 mu-law. Telephone audio is the only producer, so decoding is
/// the only direction the worker needs.
pub fn decode_mulaw(bytes: &[u8]) -> Vec<i16> {
    bytes.iter().copied().map(mulaw_to_i16).collect()
}

fn mulaw_to_i16(byte: u8) -> i16 {
    let mu = !byte;
    let sign = mu & 0x80;
    let exponent = i32::from((mu >> 4) & 0x07);
    let mantissa = i32::from(mu & 0x0f);
    let magnitude = (((mantissa << 3) + 0x84) << exponent) - 0x84;

    if sign == 0 {
        magnitude as i16
    } else {
        -(magnitude as i16)
    }
}

pub fn parse_wav_pcm16(bytes: &[u8]) -> Option<WavPcm> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }

    let mut format = None;
    let mut data = None;
    let mut offset = 12;

    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().ok()?) as usize;
        let start = offset + 8;
        let end = start.checked_add(size)?;
        if end > bytes.len() {
            return None;
        }

        match id {
            b"fmt " => {
                if size < 16 {
                    return None;
                }
                let audio_format = u16::from_le_bytes(bytes[start..start + 2].try_into().ok()?);
                let channels = u16::from_le_bytes(bytes[start + 2..start + 4].try_into().ok()?);
                let sample_rate =
                    u32::from_le_bytes(bytes[start + 4..start + 8].try_into().ok()?);
                let bits = u16::from_le_bytes(bytes[start + 14..start + 16].try_into().ok()?);
                format = Some((audio_format, channels, sample_rate, bits));
            }
            b"data" => data = Some(&bytes[start..end]),
            _ => {}
        }

        // RIFF chunks are padded to an even length.
        offset = end.checked_add(size & 1)?;
    }

    let (audio_format, channels, sample_rate, bits) = format?;
    if audio_format != 1 || channels != 1 || sample_rate != 8_000 || bits != 16 {
        return None;
    }

    Some(WavPcm {
        sample_rate,
        channels: 1,
        samples: decode_pcm16_le(data?),
    })
}

pub fn pcm16_wav(pcm: &[u8], sample_rate: u32, channels: u8) -> Vec<u8> {
    let max_data = u32::MAX as usize - 36;
    let pcm = &pcm[..pcm.len().min(max_data)];
    let data_len = pcm.len() as u32;
    let channels = u16::from(channels);

    let mut wav = Vec::with_capacity(WAV_HEADER_BYTES + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * u32::from(channels) * 2).to_le_bytes());
    wav.extend_from_slice(&(channels * 2).to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(pcm);
    wav
}

impl AudioChunk {
    /// The bytes a WAV-only transcriber should receive. Text stays text so the
    /// mock and replay fixtures keep working; PCM and mu-law gain a header.
    pub fn wav_bytes(&self) -> Vec<u8> {
        match self.encoding {
            AudioEncoding::Text | AudioEncoding::Wav => self.bytes.clone(),
            AudioEncoding::Pcm16Le => pcm16_wav(&self.bytes, self.sample_rate, self.channels),
            AudioEncoding::Mulaw8 => {
                let pcm = encode_pcm16_le(&decode_mulaw(&self.bytes));
                pcm16_wav(&pcm, self.sample_rate, self.channels)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(encoding: AudioEncoding, bytes: Vec<u8>) -> AudioChunk {
        AudioChunk {
            bytes,
            sample_rate: 8_000,
            channels: 1,
            encoding,
            at_ms: 10,
            speech: 0.9,
            music: 0.1,
        }
    }

    #[test]
    fn pcm16_round_trips_through_a_wav_header() {
        let samples = [0i16, 100, -100, i16::MAX, i16::MIN];
        let bytes = encode_pcm16_le(&samples);
        let wav = chunk(AudioEncoding::Pcm16Le, bytes).wav_bytes();

        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), WAV_HEADER_BYTES + samples.len() * 2);
        assert_eq!(
            parse_wav_pcm16(&wav),
            Some(WavPcm {
                sample_rate: 8_000,
                channels: 1,
                samples: samples.to_vec(),
            })
        );
    }

    #[test]
    fn mulaw_decodes_the_complemented_extremes() {
        assert_eq!(decode_mulaw(&[0xff, 0x7f, 0x80, 0x00]), vec![0, 0, 32_124, -32_124]);
        assert_eq!(decode_mulaw(&[]), Vec::<i16>::new());
    }

    #[test]
    fn text_and_wav_bytes_pass_through_unchanged() {
        assert_eq!(
            chunk(AudioEncoding::Text, b"hello".to_vec()).wav_bytes(),
            b"hello".to_vec()
        );
        assert_eq!(
            chunk(AudioEncoding::Wav, vec![0x52, 0x49, 0x46, 0x46]).wav_bytes(),
            vec![0x52, 0x49, 0x46, 0x46]
        );
    }

    #[test]
    fn a_truncated_or_foreign_wav_is_rejected() {
        assert_eq!(parse_wav_pcm16(b"RIFF"), None);
        assert_eq!(
            parse_wav_pcm16(b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00"),
            None
        );

        let mut wav = chunk(
            AudioEncoding::Pcm16Le,
            encode_pcm16_le(&[1, 2, 3, 4]),
        )
        .wav_bytes();
        let header = u32::from_le_bytes(wav[4..8].try_into().expect("header size")) + 8;
        wav.truncate(header as usize - 1);
        assert_eq!(parse_wav_pcm16(&wav), None);
    }
}
