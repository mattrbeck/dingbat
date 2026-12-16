//! WAV files out.

/// A 16-bit stereo PCM WAV of interleaved samples (left, right, ...).
pub fn stereo16(samples: &[i16], rate: u32) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let mut f = Vec::with_capacity(44 + data as usize);
    f.extend_from_slice(b"RIFF");
    f.extend_from_slice(&(36 + data).to_le_bytes());
    f.extend_from_slice(b"WAVEfmt ");
    for (v, n) in [(16, 4), (1, 2), (2, 2), (rate, 4), (rate * 4, 4), (4, 2), (16, 2)] {
        f.extend_from_slice(&u32::to_le_bytes(v)[..n]);
    }
    f.extend_from_slice(b"data");
    f.extend_from_slice(&data.to_le_bytes());
    for v in samples {
        f.extend_from_slice(&v.to_le_bytes());
    }
    f
}

/// `stereo16` of samples in -1..1 (clamped, scaled by 32767).
pub fn stereo16_f32(samples: &[f32], rate: u32) -> Vec<u8> {
    let s: Vec<i16> = samples.iter().map(|f| (f.clamp(-1.0, 1.0) * 32767.0) as i16).collect();
    stereo16(&s, rate)
}
