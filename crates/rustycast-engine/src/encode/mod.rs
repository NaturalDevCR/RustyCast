//! Encoders turn blocks of 48 kHz stereo `f32` into [`Packet`]s.

mod flac;
mod mp3;
mod opus;
mod pcm;

pub use flac::FlacEncoder;
pub use mp3::Mp3Encoder;
pub use opus::{OggOpusMuxer, OpusEncoder};
pub use pcm::{PcmDepth, PcmEncoder, Quantizer};

use bytes::Bytes;

use crate::Packet;

#[derive(Debug, thiserror::Error)]
#[error("{codec} encoder: {reason}")]
pub struct EncodeError {
    pub codec: &'static str,
    pub reason: String,
}

pub trait Encoder: Send {
    /// Encodes one block of [`crate::BLOCK_FRAMES`] frames. Packets may come out later.
    fn encode(&mut self, pcm: &[f32], out: &mut Vec<Packet>) -> Result<(), EncodeError>;

    /// Bytes every listener needs before the first packet.
    fn header(&self) -> Bytes {
        Bytes::new()
    }
}
