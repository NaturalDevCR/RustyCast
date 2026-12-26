use bytes::Bytes;

use super::{EncodeError, Encoder};
use crate::Packet;

/// Reduces `f32` to 16 bits with triangular dither, which turns distortion into faint noise.
pub struct Quantizer {
    random: u32,
}

impl Default for Quantizer {
    fn default() -> Self {
        Self { random: 0x2545_F491 }
    }
}

impl Quantizer {
    /// Uniform value between 0 and 1.
    #[inline]
    fn next(&mut self) -> f32 {
        self.random = self.random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.random >> 8) as f32 / (1 << 24) as f32
    }

    #[inline]
    pub fn quantize(&mut self, x: f32) -> i16 {
        // Digital silence stays silent.
        let dither = if x == 0.0 { 0.0 } else { self.next() - self.next() };
        // The conversion saturates.
        (x * 32767.0 + dither).round() as i16
    }
}

/// Raw signed 16-bit little-endian audio, as expected by Snapcast.
#[derive(Default)]
pub struct PcmEncoder {
    quantizer: Quantizer,
}

impl Encoder for PcmEncoder {
    fn encode(&mut self, pcm: &[f32], out: &mut Vec<Packet>) -> Result<(), EncodeError> {
        let data: Vec<u8> =
            pcm.iter().flat_map(|&x| self.quantizer.quantize(x).to_le_bytes()).collect();
        out.push(Packet { data: Bytes::from(data), frames: pcm.len() as u32 / 2 });
        Ok(())
    }
}
