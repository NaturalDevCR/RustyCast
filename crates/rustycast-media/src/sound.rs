use std::fs::File;
use std::path::Path;

use lofty::config::ParseOptions;
use lofty::file::{AudioFile, FileType, TaggedFileExt};
use lofty::iff::wav::{WavFile, WavFormat};
use lofty::mp4::{Mp4Codec, Mp4File};
use lofty::mpeg::{Layer, MpegFile};
use lofty::wavpack::WavPackFile;
use serde::Serialize;

/// What a file says about its sound. Nothing is decoded.
#[derive(Clone, Debug, Default, PartialEq, Serialize, utoipa::ToSchema)]
pub struct SoundInfo {
    /// For example `MP3`, `AAC` or `FLAC`. The extension if nothing else is known.
    pub format: String,
    /// In kbps, on average.
    pub bitrate: Option<u32>,
    /// In Hz.
    pub sample_rate: Option<u32>,
    /// Bits per sample. Formats that leave something out have none.
    pub bit_depth: Option<u8>,
    pub channels: Option<u8>,
    /// Whether the format keeps everything. The sound can have lost something before.
    pub lossless: Option<bool>,
}

impl SoundInfo {
    pub fn read(path: &Path) -> std::io::Result<Self> {
        File::open(path)?;
        let extension = path.extension().map(|e| e.to_string_lossy().to_uppercase());
        let extension = extension.unwrap_or_default();
        let Ok(file) = crate::tags::open(path) else {
            return Ok(Self { format: extension, ..Self::default() });
        };
        let (format, lossless) = codec(path, file.file_type());
        let known = file.properties();
        let some = |n: Option<u32>| n.filter(|n| *n > 0);
        let mut bitrate = some(known.audio_bitrate()).or_else(|| some(known.overall_bitrate()));
        if file.file_type() == FileType::Mpeg {
            bitrate = bitrate.map(usual);
        }
        Ok(Self {
            format: format.map_or(extension, str::to_owned),
            bitrate,
            sample_rate: some(known.sample_rate()),
            bit_depth: known.bit_depth().filter(|n| *n > 0 && lossless != Some(false)),
            channels: known.channels().filter(|n| *n > 0),
            lossless,
        })
    }
}

/// MP3 files of 320 kbps come out as 321, because it is calculated from their length.
fn usual(bitrate: u32) -> u32 {
    let steps = [32_u32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
    steps.into_iter().find(|s| s.abs_diff(bitrate) * 100 <= *s).unwrap_or(bitrate)
}

/// The name of what is in the file, and whether it keeps everything.
fn codec(path: &Path, file: FileType) -> (Option<&'static str>, Option<bool>) {
    fn again<F: AudioFile>(path: &Path) -> Option<F> {
        F::read_from(&mut File::open(path).ok()?, ParseOptions::new().read_tags(false)).ok()
    }
    let (name, lossless) = match file {
        FileType::Mpeg => {
            let layer = again::<MpegFile>(path).map(|f| *f.properties().layer());
            let name = match layer {
                Some(Layer::Layer1) => "MP1",
                Some(Layer::Layer2) => "MP2",
                _ => "MP3",
            };
            (name, Some(false))
        }
        FileType::Mp4 => match again::<Mp4File>(path).and_then(|f| f.properties().codec()) {
            Some(Mp4Codec::AAC) => ("AAC", Some(false)),
            Some(Mp4Codec::ALAC) => ("ALAC", Some(true)),
            Some(Mp4Codec::MP3) => ("MP3", Some(false)),
            Some(Mp4Codec::FLAC) => ("FLAC", Some(true)),
            _ => return (None, None),
        },
        FileType::Wav => {
            let raw = again::<WavFile>(path)
                .is_some_and(|f| !matches!(f.properties().format(), WavFormat::Other(_)));
            ("WAV", raw.then_some(true))
        }
        FileType::WavPack => {
            ("WavPack", again::<WavPackFile>(path).map(|f| f.properties().is_lossless()))
        }
        FileType::Aac => ("AAC", Some(false)),
        FileType::Opus => ("Opus", Some(false)),
        FileType::Vorbis => ("Vorbis", Some(false)),
        FileType::Speex => ("Speex", Some(false)),
        FileType::Mpc => ("Musepack", Some(false)),
        FileType::Flac => ("FLAC", Some(true)),
        FileType::Ape => ("Monkey's Audio", Some(true)),
        // It can contain compressed sound as well.
        FileType::Aiff => ("AIFF", None),
        _ => return (None, None),
    };
    (Some(name), lossless)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_nearly_usual_bitrates_become_usual() {
        assert_eq!([321, 319, 127, 245, 92].map(usual), [320, 320, 128, 245, 92]);
    }
}
