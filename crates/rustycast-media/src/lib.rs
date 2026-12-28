//! Everything that deals with audio files: decoding, tags and analysis.

mod analyze;
mod decode;
mod ffmpeg;
mod fingerprint;
mod key;
mod levels;
mod resample;
mod rhythm;
mod sound;
mod tags;

pub use analyze::{Analysis, AnalysisError, WAVEFORM_POINTS, analyze, content_hash};
pub use decode::{AbortHandle, DecodeError, Decoder};
pub use ffmpeg::ffmpeg_available;
pub use fingerprint::{FingerprintIndex, similarity};
pub use key::MusicalKey;
pub use levels::{Levels, measure};
pub use rhythm::{
    Anchor, Beat, DOUBTFUL_BPM, DOUBTFUL_KEY, Energy, Grid, RHYTHM_VERSION, Rhythm, detect_rhythm,
};
pub use sound::SoundInfo;
pub use tags::{Artwork, TagEdit, TagError, Tags};

use std::path::Path;

/// Extensions decoded without help.
const NATIVE: &[&str] = &[
    "mp3", "mp2", "flac", "wav", "wave", "aif", "aiff", "aifc", "caf", "ogg", "oga", "opus", "m4a",
    "m4b", "mp4", "aac",
];
/// Extensions that need ffmpeg.
const VIA_FFMPEG: &[&str] =
    &["wma", "asf", "ape", "wv", "mpc", "tta", "ac3", "eac3", "dts", "amr", "webm", "mka"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    Native,
    NeedsFfmpeg,
    NotAudio,
}

/// Decides by file name only; whether the content is any good shows when decoding it.
pub fn support(path: &Path) -> Support {
    let hidden = path.file_name().is_none_or(|n| n.to_string_lossy().starts_with('.'));
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if hidden {
        Support::NotAudio
    } else if NATIVE.contains(&ext.as_str()) {
        Support::Native
    } else if VIA_FFMPEG.contains(&ext.as_str()) {
        Support::NeedsFfmpeg
    } else {
        Support::NotAudio
    }
}
