use bytes::Bytes;
use ogg::writing::{PacketWriteEndInfo, PacketWriter};
use opus::{Application, Bitrate, Channels};

use super::{EncodeError, Encoder};
use crate::{BLOCK_FRAMES, Packet};

/// Packets are bare Opus packets; [`OggOpusMuxer`] wraps them for each listener.
pub struct OpusEncoder {
    encoder: opus::Encoder,
    buffer: Vec<u8>,
}

fn error(e: impl std::fmt::Display) -> EncodeError {
    EncodeError { codec: "Opus", reason: e.to_string() }
}

impl OpusEncoder {
    pub const MIN_KBPS: u32 = 24;
    pub const MAX_KBPS: u32 = 320;

    pub fn new(kbps: u32) -> Result<Self, EncodeError> {
        if !(Self::MIN_KBPS..=Self::MAX_KBPS).contains(&kbps) {
            return Err(error(format!("{kbps} kbit/s is not available")));
        }
        let mut encoder =
            opus::Encoder::new(rustycast_dsp::SAMPLE_RATE_HZ, Channels::Stereo, Application::Audio)
                .map_err(error)?;
        encoder.set_bitrate(Bitrate::Bits(kbps as i32 * 1000)).map_err(error)?;
        encoder.set_vbr(true).map_err(error)?;
        encoder.set_vbr_constraint(true).map_err(error)?;
        // Hardly distinguishable from 10, at a fraction of the work on small machines.
        encoder.set_complexity(7).map_err(error)?;
        Ok(Self { encoder, buffer: vec![0; 4000] })
    }
}

impl Encoder for OpusEncoder {
    fn encode(&mut self, pcm: &[f32], out: &mut Vec<Packet>) -> Result<(), EncodeError> {
        for block in pcm.chunks_exact(BLOCK_FRAMES * 2) {
            let n = self.encoder.encode_float(block, &mut self.buffer).map_err(error)?;
            let data = Bytes::copy_from_slice(&self.buffer[..n]);
            out.push(Packet { data, frames: BLOCK_FRAMES as u32 });
        }
        Ok(())
    }
}

/// Builds an Ogg stream for a single listener, starting at position zero.
pub struct OggOpusMuxer {
    writer: PacketWriter<'static, Vec<u8>>,
    serial: u32,
    position: u64,
}

impl OggOpusMuxer {
    /// 80 ms, the time RFC 7845 gives a decoder to settle when it joins a running stream.
    const PRE_SKIP: u16 = 3840;

    pub fn new(serial: u32, station: &str) -> Self {
        let mut head = b"OpusHead\x01\x02".to_vec();
        head.extend(Self::PRE_SKIP.to_le_bytes());
        head.extend(rustycast_dsp::SAMPLE_RATE_HZ.to_le_bytes());
        head.extend([0, 0, 0]);

        let mut tags = b"OpusTags".to_vec();
        let mut text = |s: &str| {
            tags.extend((s.len() as u32).to_le_bytes());
            tags.extend(s.as_bytes());
        };
        text("RustyCast");
        let comment = format!("ORGANIZATION={station}");
        let mut comments = 1u32.to_le_bytes().to_vec();
        comments.extend((comment.len() as u32).to_le_bytes());
        comments.extend(comment.as_bytes());
        tags.extend(comments);

        let mut muxer = Self { writer: PacketWriter::new(Vec::new()), serial, position: 0 };
        muxer.write(head, PacketWriteEndInfo::EndPage, 0);
        muxer.write(tags, PacketWriteEndInfo::EndPage, 0);
        muxer
    }

    fn write(&mut self, data: Vec<u8>, end: PacketWriteEndInfo, position: u64) {
        self.writer
            .write_packet(data, self.serial, end, position)
            .expect("writing to memory cannot fail");
    }

    /// Everything produced so far, starting with the headers.
    pub fn take(&mut self) -> Bytes {
        Bytes::from(std::mem::take(self.writer.inner_mut()))
    }

    /// Adds packets and closes the page.
    pub fn push(&mut self, packets: &[Packet]) {
        for (i, packet) in packets.iter().enumerate() {
            self.position += packet.frames as u64;
            // A page should not last longer than a second.
            let last = i + 1 == packets.len() || i % 50 == 49;
            let end =
                if last { PacketWriteEndInfo::EndPage } else { PacketWriteEndInfo::NormalPacket };
            self.write(packet.data.to_vec(), end, self.position);
        }
    }
}
