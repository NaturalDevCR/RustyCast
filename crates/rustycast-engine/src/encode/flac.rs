use bytes::Bytes;
use flacenc::bitsink::ByteSink;
use flacenc::component::{BitRepr, StreamInfo};
use flacenc::error::{Verified, Verify};
use flacenc::source::{Fill, FrameBuf};
use rustycast_dsp::SAMPLE_RATE_HZ;

use super::{EncodeError, Encoder, Quantizer};
use crate::{BLOCK_FRAMES, Packet};

/// 80 ms. The FLAC streamable subset allows at most 4608 samples.
const BLOCK: usize = BLOCK_FRAMES * 4;
const BITS: usize = 16;

/// Lossless 16-bit FLAC. Every packet is one FLAC frame.
pub struct FlacEncoder {
    config: Verified<flacenc::config::Encoder>,
    info: StreamInfo,
    buffer: FrameBuf,
    pending: Vec<i32>,
    quantizer: Quantizer,
    number: usize,
}

fn error(e: impl std::fmt::Debug) -> EncodeError {
    EncodeError { codec: "FLAC", reason: format!("{e:?}") }
}

impl FlacEncoder {
    pub fn new() -> Result<Self, EncodeError> {
        let mut config = flacenc::config::Encoder::default();
        config.block_size = BLOCK;
        config.multithread = false;
        Ok(Self {
            config: config.into_verified().map_err(|(_, e)| error(e))?,
            info: StreamInfo::new(SAMPLE_RATE_HZ as usize, 2, BITS).map_err(error)?,
            buffer: FrameBuf::with_size(2, BLOCK).map_err(error)?,
            pending: Vec::with_capacity(BLOCK * 2),
            quantizer: Quantizer::default(),
            number: 0,
        })
    }
}

impl Encoder for FlacEncoder {
    fn encode(&mut self, pcm: &[f32], out: &mut Vec<Packet>) -> Result<(), EncodeError> {
        for &x in pcm {
            self.pending.push(self.quantizer.quantize(x) as i32);
            if self.pending.len() == BLOCK * 2 {
                self.buffer.fill_interleaved(&self.pending).map_err(error)?;
                self.pending.clear();
                let frame = flacenc::encode_fixed_size_frame(
                    &self.config,
                    &self.buffer,
                    self.number,
                    &self.info,
                )
                .map_err(error)?;
                self.number = (self.number + 1) % (1 << 31);
                let mut sink = ByteSink::new();
                frame.write(&mut sink).map_err(error)?;
                out.push(Packet { data: Bytes::from(sink.into_inner()), frames: BLOCK as u32 });
            }
        }
        Ok(())
    }

    fn header(&self) -> Bytes {
        let mut h = b"fLaC".to_vec();
        // The only metadata block: STREAMINFO, 34 bytes.
        h.extend([0x80, 0, 0, 34]);
        h.extend((BLOCK as u16).to_be_bytes());
        h.extend((BLOCK as u16).to_be_bytes());
        // Frame sizes unknown.
        h.extend([0; 6]);
        // 20 bits rate, 3 bits channels - 1, 5 bits depth - 1, 36 bits length (unknown).
        let packed = (SAMPLE_RATE_HZ as u64) << 44 | 1 << 41 | (BITS as u64 - 1) << 36;
        h.extend(packed.to_be_bytes());
        h.extend([0; 16]);
        Bytes::from(h)
    }
}
