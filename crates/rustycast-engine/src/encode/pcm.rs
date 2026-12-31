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

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum PcmDepth {
    #[default]
    S16,
    S24,
}

pub struct PcmEncoder {
    quantizer: Quantizer,
    pub depth: PcmDepth,
    pub dither: bool,
}

impl Default for PcmEncoder {
    fn default() -> Self {
        Self { quantizer: Quantizer::default(), depth: PcmDepth::S16, dither: true }
    }
}

impl Encoder for PcmEncoder {
    fn encode(&mut self, pcm: &[f32], out: &mut Vec<Packet>) -> Result<(), EncodeError> {
        let data: Vec<u8> = match self.depth {
            PcmDepth::S16 => pcm
                .iter()
                .flat_map(|&x| {
                    let sample = if self.dither {
                        self.quantizer.quantize(x)
                    } else {
                        // Exact inverse of signed 16-bit PCM decoding, saturating at full scale.
                        (x * 32768.0).round() as i16
                    };
                    sample.to_le_bytes()
                })
                .collect(),
            // Snapserver reads signed 24-bit samples in the low bits of a 32-bit word.
            PcmDepth::S24 => pcm
                .iter()
                .flat_map(|&x| {
                    let noise = if self.dither && x != 0.0 {
                        self.quantizer.next() - self.quantizer.next()
                    } else {
                        0.0
                    };
                    let sample = ((x as f64 * 8388608.0 + noise as f64).round() as i32)
                        .clamp(-8388608, 8388607);
                    sample.to_le_bytes()
                })
                .collect(),
        };
        out.push(Packet { data: Bytes::from(data), frames: pcm.len() as u32 / 2 });
        Ok(())
    }
}
