use std::fs::File;
use std::path::Path;
use std::process::Child;
use std::sync::{Arc, Mutex, OnceLock};

use rustycast_dsp::SAMPLE_RATE_HZ;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::Timestamp;

use crate::ffmpeg::{FfmpegDecoder, ffmpeg_available};
use crate::resample::Resampler;
use crate::{Support, support};

/// A few damaged packets are skipped silently. Files with more than this in a row are rejected.
const MAX_BAD_PACKETS: u32 = 200;
/// Packets at the start that show how the timestamps relate to what is really decoded, and how many
/// of them may be irregular.
const PROBED_PACKETS: usize = 40;
const IRREGULAR_PACKETS: usize = 8;
/// What is decoded and thrown away after a jump, until codecs and filters no longer notice it.
const CODEC_SETTLE_SECS: i64 = 1;
const FILTER_SETTLE_FRAMES: u64 = SAMPLE_RATE_HZ as u64 / 2;

#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[error("cannot read the file: {0}")]
    Io(#[from] std::io::Error),
    #[error("this format needs ffmpeg, which is not installed")]
    NeedsFfmpeg,
    #[error("not a supported audio file: {0}")]
    Unsupported(String),
    #[error("the file is damaged: {0}")]
    Damaged(String),
    #[error("the file contains no audio")]
    Empty,
}

enum Backend {
    Native(Box<NativeDecoder>),
    Ffmpeg(FfmpegDecoder),
}

struct NativeDecoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    /// Timestamps count this many per second, if they count whole frames at all.
    ticks: Option<u32>,
    rate: u32,
    resampler: Option<Resampler>,
    samples: Vec<f32>,
    /// The audio of the latest packet at the rate of the file.
    stereo: Vec<f32>,
    /// Converted audio that was not asked for yet.
    ready: Vec<f32>,
    bad_packets: u32,
}

/// Turns an audio file into interleaved stereo `f32` at 48 kHz.
pub struct Decoder {
    backend: Backend,
    frames: u64,
    finished: bool,
}

/// Unblocks a [`Decoder`] that waits for a stuck external process.
#[derive(Clone, Default)]
pub struct AbortHandle(Option<Arc<Mutex<Child>>>);

impl AbortHandle {
    pub fn abort(&self) {
        if let Some(child) = &self.0 {
            let _ = child.lock().unwrap_or_else(|e| e.into_inner()).kill();
        }
    }
}

fn codecs() -> &'static CodecRegistry {
    static CODECS: OnceLock<CodecRegistry> = OnceLock::new();
    CODECS.get_or_init(|| {
        let mut registry = CodecRegistry::new();
        symphonia::default::register_enabled_codecs(&mut registry);
        registry.register_audio_decoder::<symphonia_adapter_libopus::OpusDecoder>();
        registry
    })
}

impl Decoder {
    pub fn open(path: &Path) -> Result<Self, DecodeError> {
        let file = File::open(path)?;
        if !file.metadata()?.is_file() {
            return Err(DecodeError::Unsupported("not a regular file".into()));
        }
        let backend = match support(path) {
            Support::NeedsFfmpeg => Self::open_ffmpeg(path)?,
            _ => match Self::open_native(file, path) {
                Err(DecodeError::Unsupported(_)) if ffmpeg_available() => Self::open_ffmpeg(path)?,
                other => other?,
            },
        };
        Ok(Self { backend, frames: 0, finished: false })
    }

    /// Opens the file somewhere before `frame`, counted at 48 kHz, and returns where the audio
    /// begins. Goes on sample by sample like [`Decoder::open`] would, except for the rounding of
    /// codecs with losses. Where that cannot be promised, it begins at 0.
    ///
    /// Damage in the skipped part is not noticed. A complete decoder leaves damaged packets out,
    /// and is then a few milliseconds ahead of this one.
    pub fn open_near(path: &Path, frame: u64) -> Result<(Self, u64), DecodeError> {
        let mut decoder = Self::open(path)?;
        if let Backend::Native(native) = &mut decoder.backend {
            if let Some(start) = native.jump(frame) {
                decoder.frames = start;
                return Ok((decoder, start));
            }
            decoder = Self::open(path)?;
        }
        Ok((decoder, 0))
    }

    fn open_ffmpeg(path: &Path) -> Result<Backend, DecodeError> {
        if !ffmpeg_available() {
            return Err(DecodeError::NeedsFfmpeg);
        }
        Ok(Backend::Ffmpeg(FfmpegDecoder::open(path)?))
    }

    fn open_native(file: File, path: &Path) -> Result<Backend, DecodeError> {
        let unsupported = |e: SymphoniaError| DecodeError::Unsupported(e.to_string());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let stream = MediaSourceStream::new(Box::new(file), Default::default());
        let format = symphonia::default::get_probe()
            .probe(&hint, stream, FormatOptions::default(), MetadataOptions::default())
            .map_err(unsupported)?;
        let track = format
            .default_track(TrackType::Audio)
            .ok_or_else(|| DecodeError::Unsupported("no audio track".into()))?;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|p| p.audio())
            .ok_or_else(|| DecodeError::Unsupported("unknown codec".into()))?;
        let decoder = codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default())
            .map_err(unsupported)?;
        let track_id = track.id;
        let ticks = track.time_base.filter(|t| t.numer.get() == 1).map(|t| t.denom.get());
        Ok(Backend::Native(Box::new(NativeDecoder {
            format,
            decoder,
            track_id,
            ticks,
            rate: 0,
            resampler: None,
            samples: Vec::new(),
            stereo: Vec::new(),
            ready: Vec::new(),
            bad_packets: 0,
        })))
    }

    pub fn abort_handle(&self) -> AbortHandle {
        match &self.backend {
            Backend::Ffmpeg(f) => AbortHandle(Some(f.child())),
            Backend::Native(_) => AbortHandle(None),
        }
    }

    /// Frames delivered so far.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Appends the next piece of audio to `out`. Returns false once everything has been delivered.
    pub fn read(&mut self, out: &mut Vec<f32>) -> Result<bool, DecodeError> {
        if self.finished {
            return Ok(false);
        }
        let before = out.len();
        let more = match &mut self.backend {
            Backend::Ffmpeg(f) => f.read(out)?,
            Backend::Native(native) => native.read(out)?,
        };
        self.frames += (out.len() - before) as u64 / 2;
        if !more {
            self.finished = true;
            if self.frames == 0 {
                return Err(DecodeError::Empty);
            }
        }
        Ok(more)
    }
}

impl NativeDecoder {
    fn read(&mut self, out: &mut Vec<f32>) -> Result<bool, DecodeError> {
        if !self.ready.is_empty() {
            out.append(&mut self.ready);
            return Ok(true);
        }
        let more = self.packet()?;
        let Some((_, rate)) = more else {
            if let Some(r) = &mut self.resampler {
                r.finish(out).map_err(DecodeError::Unsupported)?;
            }
            return Ok(false);
        };
        if rate != self.rate {
            if let Some(r) = &mut self.resampler {
                r.finish(out).map_err(DecodeError::Unsupported)?;
            }
            self.set_rate(rate)?;
        }
        self.convert(0, out)?;
        Ok(true)
    }

    fn set_rate(&mut self, rate: u32) -> Result<(), DecodeError> {
        self.resampler = Resampler::new(rate, SAMPLE_RATE_HZ).map_err(DecodeError::Unsupported)?;
        self.rate = rate;
        Ok(())
    }

    /// Turns the latest packet, without its first frames, into 48 kHz.
    fn convert(&mut self, skip: usize, out: &mut Vec<f32>) -> Result<(), DecodeError> {
        let stereo = &self.stereo[skip * 2..];
        match &mut self.resampler {
            Some(r) => r.push(stereo, out).map_err(DecodeError::Unsupported)?,
            None => out.extend_from_slice(stereo),
        }
        Ok(())
    }

    /// Continues shortly before `frame`. After `None` the decoder is of no use any more.
    fn jump(&mut self, frame: u64) -> Option<u64> {
        // The encoder delay and packets that cannot be decoded shift the audio against the
        // timestamps. Usually that only happens at the very start.
        let mut frames = 0i64;
        let mut shift = None;
        for i in 0..PROBED_PACKETS {
            let (pts, rate) = self.packet().ok()??;
            if self.ticks != Some(rate) || i > 0 && rate != self.rate {
                return None;
            }
            self.rate = rate;
            let now = Some(frames - pts);
            if i > IRREGULAR_PACKETS && shift != now {
                return None;
            }
            shift = now;
            frames += self.stereo.len() as i64 / 2;
        }
        let (shift, rate) = (shift?, self.rate);

        // Both rates meet again after this many frames, so no fraction of a frame gets lost.
        let common = gcd(rate, SAMPLE_RATE_HZ);
        let (from, to) = (u64::from(rate / common), u64::from(SAMPLE_RATE_HZ / common));
        let steps = frame.checked_sub(FILTER_SETTLE_FRAMES)? / to;
        let start = i64::try_from(steps * from).ok()?;
        let seek = start - shift - CODEC_SETTLE_SECS * i64::from(rate);
        if seek <= frames {
            return None;
        }
        let to_ts = SeekTo::Timestamp { ts: Timestamp::from(seek), track_id: self.track_id };
        self.format.seek(SeekMode::Accurate, to_ts).ok()?;
        self.decoder.reset();
        self.set_rate(rate).ok()?;
        loop {
            let (pts, now) = self.packet().ok()??;
            let skip = start - (pts + shift);
            if skip < 0 || now != rate {
                return None;
            }
            let skip = skip as usize;
            if skip < self.stereo.len() / 2 {
                let mut ready = Vec::new();
                self.convert(skip, &mut ready).ok()?;
                self.ready = ready;
                return Some(steps * to);
            }
        }
    }

    /// Decodes the next packet with audio. Returns its timestamp and rate, or `None` at the end.
    fn packet(&mut self) -> Result<Option<(i64, u32)>, DecodeError> {
        let Self { format, decoder, track_id, samples, stereo, bad_packets, .. } = self;
        loop {
            let packet = match format.next_packet() {
                Ok(Some(packet)) => packet,
                // A chained Ogg stream starts over here. The first link is the actual track.
                Ok(None) | Err(SymphoniaError::ResetRequired) => return Ok(None),
                // Truncated downloads are common. Whatever came before is still playable.
                Err(SymphoniaError::IoError(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    return Ok(None);
                }
                Err(SymphoniaError::DecodeError(e)) => {
                    *bad_packets += 1;
                    if *bad_packets > MAX_BAD_PACKETS {
                        return Err(DecodeError::Damaged(e.into()));
                    }
                    continue;
                }
                Err(e) => return Err(DecodeError::Damaged(e.to_string())),
            };
            if packet.track_id != *track_id {
                continue;
            }
            let decoded = match decoder.decode(&packet) {
                Ok(decoded) => decoded,
                Err(SymphoniaError::DecodeError(_) | SymphoniaError::IoError(_)) => {
                    *bad_packets += 1;
                    if *bad_packets > MAX_BAD_PACKETS {
                        return Err(DecodeError::Damaged("too many errors".into()));
                    }
                    continue;
                }
                Err(e) => return Err(DecodeError::Damaged(e.to_string())),
            };
            *bad_packets = 0;
            if decoded.frames() == 0 {
                continue;
            }
            let (rate, channels) = (decoded.spec().rate(), decoded.num_planes());
            decoded.copy_to_vec_interleaved(samples);
            if channels == 0 || rate == 0 {
                return Err(DecodeError::Unsupported("invalid audio parameters".into()));
            }
            stereo.clear();
            to_stereo(samples, channels, stereo);
            return Ok(Some((packet.pts.get(), rate)));
        }
    }
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// Mono goes to both sides. Surround follows the usual order: L, R, C, LFE, then pairs.
fn to_stereo(input: &[f32], channels: usize, out: &mut Vec<f32>) {
    const MINUS_3_DB: f32 = std::f32::consts::FRAC_1_SQRT_2;
    match channels {
        1 => out.extend(input.iter().flat_map(|&x| [x, x])),
        2 => out.extend_from_slice(input),
        _ => {
            let pairs = channels.saturating_sub(4) / 2;
            let scale = 1.0 / (1.0 + MINUS_3_DB * (1 + pairs) as f32);
            for frame in input.chunks_exact(channels) {
                let center = frame[2] * MINUS_3_DB;
                let (mut l, mut r) = (frame[0] + center, frame[1] + center);
                for pair in frame.get(4..).unwrap_or_default().chunks_exact(2) {
                    l += pair[0] * MINUS_3_DB;
                    r += pair[1] * MINUS_3_DB;
                }
                out.extend([l * scale, r * scale]);
            }
        }
    }
}
