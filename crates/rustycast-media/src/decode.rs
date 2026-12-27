use std::fs::File;
use std::path::Path;
use std::process::Child;
use std::sync::{Arc, Mutex, OnceLock};

use rustycast_dsp::SAMPLE_RATE_HZ;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

use crate::ffmpeg::{FfmpegDecoder, ffmpeg_available};
use crate::resample::Resampler;
use crate::{Support, support};

/// A few damaged packets are skipped silently. Files with more than this in a row are rejected.
const MAX_BAD_PACKETS: u32 = 200;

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
    rate: u32,
    resampler: Option<Resampler>,
    samples: Vec<f32>,
    stereo: Vec<f32>,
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
        Ok(Backend::Native(Box::new(NativeDecoder {
            format,
            decoder,
            track_id,
            rate: 0,
            resampler: None,
            samples: Vec::new(),
            stereo: Vec::new(),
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
        let Self { format, decoder, track_id, rate, resampler, samples, stereo, bad_packets } =
            self;
        let resample = |e: String| DecodeError::Unsupported(e);
        loop {
            let packet = match format.next_packet() {
                Ok(Some(packet)) => packet,
                // A chained Ogg stream starts over here. The first link is the actual track.
                Ok(None) | Err(SymphoniaError::ResetRequired) => {
                    if let Some(r) = resampler {
                        r.finish(out).map_err(resample)?;
                    }
                    return Ok(false);
                }
                // Truncated downloads are common. Whatever came before is still playable.
                Err(SymphoniaError::IoError(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    if let Some(r) = resampler {
                        r.finish(out).map_err(resample)?;
                    }
                    return Ok(false);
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
            let (new_rate, channels) = (decoded.spec().rate(), decoded.num_planes());
            decoded.copy_to_vec_interleaved(samples);
            if channels == 0 || new_rate == 0 {
                return Err(DecodeError::Unsupported("invalid audio parameters".into()));
            }
            if new_rate != *rate {
                if let Some(r) = resampler {
                    r.finish(out).map_err(resample)?;
                }
                *resampler = Resampler::new(new_rate, SAMPLE_RATE_HZ).map_err(resample)?;
                *rate = new_rate;
            }
            stereo.clear();
            to_stereo(samples, channels, stereo);
            match resampler {
                Some(r) => r.push(stereo, out).map_err(resample)?,
                None => out.extend_from_slice(stereo),
            }
            return Ok(true);
        }
    }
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
