//! Synthesized 0.1s tech confirmation earcon played asynchronously via Windows WinMM `PlaySoundW`.

use std::sync::OnceLock;

static EARCON_WAV: OnceLock<Vec<u8>> = OnceLock::new();

/// Build a 100ms 16kHz 16-bit mono PCM WAV buffer with a gentle Hann-windowed 880Hz->1320Hz chime.
pub fn build_earcon_wav() -> Vec<u8> {
    let sample_rate: u32 = 16_000;
    let total_samples: usize = 1_600; // 100ms
    let data_bytes = (total_samples * 2) as u32;
    let riff_size = 36 + data_bytes;

    let mut buf = Vec::with_capacity(44 + data_bytes as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&riff_size.to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    buf.extend_from_slice(&1u16.to_le_bytes()); // Mono
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // Byte rate
    buf.extend_from_slice(&2u16.to_le_bytes()); // Block align
    buf.extend_from_slice(&16u16.to_le_bytes()); // Bits per sample
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());

    let mut phase = 0.0_f32;
    for i in 0..total_samples {
        let t = i as f32 / total_samples as f32;
        let freq = if t < 0.45 { 880.0 } else { 1320.0 };
        // Smooth Hann envelope so there is zero click at start or end.
        let env = 0.5 * (1.0 - (2.0 * std::f32::consts::PI * t).cos());
        phase += 2.0 * std::f32::consts::PI * freq / sample_rate as f32;
        let sample = (phase.sin() * env * 0.22 * i16::MAX as f32) as i16;
        buf.extend_from_slice(&sample.to_le_bytes());
    }

    buf
}

#[cfg(windows)]
pub fn play_earcon_async() {
    use windows::core::PCWSTR;
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

    let wav = EARCON_WAV.get_or_init(build_earcon_wav);
    unsafe {
        let _ = PlaySoundW(
            PCWSTR(wav.as_ptr() as *const u16),
            None,
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        );
    }
}

#[cfg(not(windows))]
pub fn play_earcon_async() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earcon_wav_header_is_valid() {
        let wav = build_earcon_wav();
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(wav.len(), 44 + 1600 * 2);
    }
}
