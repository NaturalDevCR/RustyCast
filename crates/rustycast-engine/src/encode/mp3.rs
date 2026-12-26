use bytes::Bytes;
use mp3lame_encoder::{Bitrate, Builder, InterleavedPcm, Mode, Quality, VbrMode};

use super::{EncodeError, Encoder};
use crate::Packet;

const FRAMES: u32 = 1152;

/// Constant bitrate MP3. Every packet is exactly one MP3 frame.
pub struct Mp3Encoder {
    lame: mp3lame_encoder::Encoder,
    pending: Vec<u8>,
}

fn error(e: impl std::fmt::Display) -> EncodeError {
    EncodeError { codec: "MP3", reason: e.to_string() }
}

impl Mp3Encoder {
    pub const BITRATES: &[u32] = &[64, 80, 96, 112, 128, 160, 192, 224, 256, 320];

    pub fn new(kbps: u32) -> Result<Self, EncodeError> {
        let bitrate = match kbps {
            64 => Bitrate::Kbps64,
            80 => Bitrate::Kbps80,
            96 => Bitrate::Kbps96,
            112 => Bitrate::Kbps112,
            128 => Bitrate::Kbps128,
            160 => Bitrate::Kbps160,
            192 => Bitrate::Kbps192,
            224 => Bitrate::Kbps224,
            256 => Bitrate::Kbps256,
            320 => Bitrate::Kbps320,
            _ => return Err(error(format!("{kbps} kbit/s is not available"))),
        };
        let rate = std::num::NonZeroU32::new(rustycast_dsp::SAMPLE_RATE_HZ);
        let lame = Builder::new()
            .ok_or_else(|| error("out of memory"))?
            .with_num_channels(2)
            .and_then(|b| b.with_sample_rate(rustycast_dsp::SAMPLE_RATE_HZ))
            .and_then(|b| b.with_output_sample_rate(rate))
            .and_then(|b| b.with_brate(bitrate))
            .and_then(|b| b.with_vbr_mode(VbrMode::Off))
            .and_then(|b| b.with_mode(Mode::JointStereo))
            .and_then(|b| b.with_quality(Quality::Good))
            // The info frame describes files; in a stream it would be an audible gap.
            .and_then(|b| b.with_to_write_vbr_tag(false))
            .and_then(|b| b.build())
            .map_err(error)?;
        Ok(Self { lame, pending: Vec::with_capacity(8192) })
    }
}

/// Length of the MP3 frame at the start of `data`, for the 48 kHz MPEG-1 streams made here.
fn frame_length(data: &[u8]) -> Option<usize> {
    const KBPS: [usize; 16] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0];
    if data[0] != 0xFF || data[1] & 0xFE != 0xFA || data[2] & 0x0C != 0x04 {
        return None;
    }
    let kbps = KBPS[(data[2] >> 4) as usize];
    let padding = (data[2] >> 1 & 1) as usize;
    (kbps > 0).then_some(kbps * 3 + padding)
}

impl Encoder for Mp3Encoder {
    fn encode(&mut self, pcm: &[f32], out: &mut Vec<Packet>) -> Result<(), EncodeError> {
        // Worst case according to the LAME documentation.
        self.pending.reserve(pcm.len() / 2 * 5 / 4 + 7200);
        self.lame.encode_to_vec(InterleavedPcm(pcm), &mut self.pending).map_err(error)?;
        let mut used = 0;
        while self.pending.len() - used >= 4 {
            let length =
                frame_length(&self.pending[used..]).ok_or_else(|| error("lost synchronization"))?;
            if self.pending.len() - used < length {
                break;
            }
            let data = Bytes::copy_from_slice(&self.pending[used..used + length]);
            out.push(Packet { data, frames: FRAMES });
            used += length;
        }
        self.pending.drain(..used);
        Ok(())
    }
}
