//! A mono 16-bit wav file of samples (-1 to 1): what `aplay` plays.

pub fn encode(samples: &[f32], rate: u32) -> Vec<u8> {
    let data = samples.len() as u32 * 2;
    let mut w = Vec::with_capacity(44 + data as usize);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());   // PCM
    w.extend_from_slice(&1u16.to_le_bytes());   // mono
    w.extend_from_slice(&rate.to_le_bytes());
    w.extend_from_slice(&(rate * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data.to_le_bytes());
    for x in samples { let v = if x.is_nan() { 0 } else { (x.clamp(-1.0, 1.0) * 32767.0).round() as i16 }; w.extend_from_slice(&v.to_le_bytes()); }
    w
}
