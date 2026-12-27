//! Makes the file that goes into the library, with FFmpeg.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::failure::{Failure, FailureKind};
use crate::memory::Memory;
use crate::process::{Cancelled, Limits, ProcessError, command, run};
use crate::split::Chapter;

const PROBE: Limits = Limits { total: Duration::from_secs(60), silence: Duration::from_secs(60) };
/// FFmpeg says nothing while it works.
const CONVERT: Limits =
    Limits { total: Duration::from_secs(3 * 3600), silence: Duration::from_secs(3 * 3600) };

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = DownloadFormat)]
pub enum Format {
    /// As the site offers it, if RustyCast can play it.
    #[default]
    Original,
    Mp3,
    M4a,
    Opus,
    Ogg,
    Flac,
}

/// What can be chosen, in kbps.
pub const QUALITIES: [u32; 4] = [128, 192, 256, 320];

/// The programs that read and write sound.
#[derive(Clone)]
pub struct Ffmpeg {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    /// Where they run.
    pub home: PathBuf,
    pub memory: Memory,
}

/// The sound in a file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sound {
    pub codec: String,
    /// In kbps, if it is known.
    pub bitrate: Option<f64>,
    pub channels: u32,
    /// In seconds.
    pub duration: Option<f64>,
    /// AAC of a kind that only some programs can play.
    pub efficient: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Encoder {
    Copy,
    /// With this many kbps.
    To(&'static str, u32),
    Flac,
}

#[derive(Debug, PartialEq)]
struct Plan {
    encoder: Encoder,
    extension: &'static str,
}

#[derive(Deserialize)]
struct Probed {
    #[serde(default)]
    streams: Vec<Stream>,
    format: Option<Container>,
    #[serde(default)]
    chapters: Vec<ProbedChapter>,
}

#[derive(Deserialize)]
struct ProbedChapter {
    start_time: Option<String>,
    #[serde(default)]
    tags: std::collections::HashMap<String, String>,
}

#[derive(Deserialize)]
struct Stream {
    codec_name: Option<String>,
    profile: Option<String>,
    bit_rate: Option<String>,
    channels: Option<u32>,
}

#[derive(Deserialize)]
struct Container {
    duration: Option<String>,
    bit_rate: Option<String>,
}

/// Looks at the sound in a file.
pub fn probe(tools: &Ffmpeg, file: &Path, cancelled: Cancelled) -> Result<Sound, Failure> {
    let mut c = command(&tools.ffprobe, &tools.home);
    c.args(["-v", "error", "-select_streams", "a:0", "-of", "json", "-show_entries"]);
    c.arg("stream=codec_name,profile,bit_rate,channels:format=duration,bit_rate").arg(file);
    let out = run(c, PROBE, &tools.memory, cancelled, &mut |_| {}).map_err(|e| bad(e, file))?;
    let damaged = || Failure::new(FailureKind::Damaged, "there is no sound in the file");
    let probed: Probed = serde_json::from_str(&out.stdout).map_err(|_| damaged())?;
    let stream = probed.streams.into_iter().next().ok_or_else(damaged)?;
    let number = |text: Option<String>| text?.parse::<f64>().ok().filter(|n| *n > 0.0);
    let (duration, whole) = match probed.format {
        Some(f) => (number(f.duration), number(f.bit_rate)),
        None => (None, None),
    };
    Ok(Sound {
        codec: stream.codec_name.ok_or_else(damaged)?,
        bitrate: number(stream.bit_rate).or(whole).map(|b| b / 1000.0),
        channels: stream.channels.unwrap_or(2),
        duration,
        efficient: stream.profile.is_some_and(|p| p.starts_with("HE-AAC")),
    })
}

/// The chapters that a file says it has.
pub fn chapters(
    tools: &Ffmpeg,
    file: &Path,
    cancelled: Cancelled,
) -> Result<Vec<Chapter>, Failure> {
    let mut c = command(&tools.ffprobe, &tools.home);
    c.args(["-v", "error", "-of", "json", "-show_chapters"]).arg(file);
    let out = run(c, PROBE, &tools.memory, cancelled, &mut |_| {}).map_err(|e| bad(e, file))?;
    let probed: Probed = serde_json::from_str(&out.stdout)
        .map_err(|_| Failure::new(FailureKind::Damaged, "the chapters cannot be read"))?;
    let chapter = |c: ProbedChapter| {
        let start = c.start_time?.parse().ok()?;
        let title = c.tags.into_iter().find(|(name, _)| name.eq_ignore_ascii_case("title"));
        Some(Chapter { start, title: title.map(|(_, title)| title).unwrap_or_default() })
    };
    Ok(probed.chapters.into_iter().filter_map(chapter).collect())
}

fn bad(e: ProcessError, file: &Path) -> Failure {
    let mut failure = Failure::from(e);
    failure.message = failure.message.replace(&*file.to_string_lossy(), "the file");
    if let Some(folder) = file.parent() {
        failure.message = failure.message.replace(&*folder.to_string_lossy(), "…");
    }
    failure
}

fn plan(sound: &Sound, format: Format, quality: u32) -> Plan {
    let codec = sound.codec.as_str();
    let copy = |extension| Plan { encoder: Encoder::Copy, extension };
    let to = |encoder, extension| {
        // More than this, an encoder refuses for a single channel.
        let most = match encoder {
            "libopus" if sound.channels == 1 => 256,
            "libvorbis" if sound.channels == 1 => 192,
            _ => u32::MAX,
        };
        Plan { encoder: Encoder::To(encoder, quality.min(most)), extension }
    };
    // Every new conversion loses something, so one that wins little is not worth it. Without a known
    // bitrate, it may be much too large.
    let fits = |wanted: &str| {
        let small = sound.bitrate.is_some_and(|b| b <= f64::from(quality) * 1.1);
        codec == wanted && small && !sound.efficient
    };
    match format {
        Format::Original => match codec {
            "opus" => copy("opus"),
            "aac" if !sound.efficient => copy("m4a"),
            "alac" => copy("m4a"),
            "mp3" => copy("mp3"),
            "vorbis" => copy("ogg"),
            "flac" => copy("flac"),
            _ => Plan { encoder: Encoder::To("libopus", 192), extension: "opus" },
        },
        Format::Mp3 if fits("mp3") => copy("mp3"),
        Format::Mp3 => to("libmp3lame", "mp3"),
        Format::M4a if fits("aac") => copy("m4a"),
        Format::M4a => to("aac", "m4a"),
        Format::Opus if fits("opus") => copy("opus"),
        Format::Opus => to("libopus", "opus"),
        Format::Ogg if fits("vorbis") => copy("ogg"),
        Format::Ogg => to("libvorbis", "ogg"),
        Format::Flac if codec == "flac" => copy("flac"),
        Format::Flac => Plan { encoder: Encoder::Flac, extension: "flac" },
    }
}

/// The extension of a part of a recording, which [`cut`] gives it.
pub fn part_extension(sound: &Sound, format: Format, quality: u32) -> &'static str {
    part_plan(sound, format, quality).extension
}

/// About how large a second of a part is, in bytes.
pub fn part_rate(sound: &Sound, format: Format, quality: u32) -> f64 {
    let kbps = match part_plan(sound, format, quality).encoder {
        Encoder::Copy => sound.bitrate.unwrap_or(320.0),
        Encoder::To(_, quality) => f64::from(quality),
        Encoder::Flac => 1100.0,
    };
    kbps * 125.0
}

fn part_plan(sound: &Sound, format: Format, quality: u32) -> Plan {
    let flac = Plan { encoder: Encoder::Flac, extension: "flac" };
    let codec = sound.codec.as_str();
    let exact = codec.starts_with("pcm_") || matches!(codec, "ape" | "wavpack" | "tta");
    match plan(sound, format, quality) {
        // Copied, its header would say that it lasts as long as the whole recording.
        Plan { extension: "flac", .. } => flac,
        // The original can be in the trash afterwards, so nothing of it may be lost.
        _ if format == Format::Original && exact => flac,
        plan => plan,
    }
}

/// Whether so much is missing that a file cannot be whole.
fn too_short(duration: f64, expected: f64) -> bool {
    expected - duration > f64::max(3.0, expected * 0.1)
}

/// Which part of a recording is wanted, in seconds.
#[derive(Clone, Copy, Debug)]
pub struct Piece {
    pub start: f64,
    pub length: f64,
}

/// How far the length of a part may be off, in seconds. Copied sound can only be cut between two of
/// its packets, and some programs count the silence that encoders add.
const INEXACT: f64 = 0.5;

/// Makes `<out>.<extension>` from a part of a recording, without any tags. Gives the extension.
pub fn cut(
    tools: &Ffmpeg,
    file: &Path,
    sound: &Sound,
    out: &Path,
    (format, quality): (Format, u32),
    piece: Piece,
    cancelled: Cancelled,
) -> Result<&'static str, Failure> {
    let plan = part_plan(sound, format, quality);
    let out = out.with_added_extension(plan.extension);
    write(tools, file, sound, &out, &plan, Some(piece), cancelled)?;
    let made = probe(tools, &out, cancelled)?.duration.unwrap_or(0.0);
    let expected = piece.length;
    if made <= 0.0 || (made - expected).abs() > INEXACT {
        return Err(Failure::new(
            FailureKind::Damaged,
            format!("a part has {made:.1} seconds instead of {expected:.1}"),
        ));
    }
    Ok(plan.extension)
}

/// Makes `<folder>/song.<extension>` from a file, without any tags. `expected` is how long the song
/// is according to the site, in seconds. Gives the extension.
pub fn convert(
    tools: &Ffmpeg,
    file: &Path,
    folder: &Path,
    format: Format,
    quality: u32,
    expected: Option<f64>,
    cancelled: Cancelled,
) -> Result<&'static str, Failure> {
    let sound = probe(tools, file, cancelled)?;
    let plan = plan(&sound, format, quality);
    let extension = plan.extension;
    let out = folder.join(format!("song.{extension}"));
    write(tools, file, &sound, &out, &plan, None, cancelled)?;
    let made = probe(tools, &out, cancelled)?.duration.unwrap_or(0.0);
    // The site can be wrong, the file is not: a preview of 30 seconds is no song.
    let expected = expected.or(sound.duration);
    if made <= 0.0 || expected.is_some_and(|expected| too_short(made, expected)) {
        let expected = expected.unwrap_or(0.0);
        return Err(Failure::new(
            FailureKind::Damaged,
            format!("the file has {made:.0} seconds, and the song {expected:.0}"),
        ));
    }
    Ok(extension)
}

fn write(
    tools: &Ffmpeg,
    file: &Path,
    sound: &Sound,
    out: &Path,
    plan: &Plan,
    piece: Option<Piece>,
    cancelled: Cancelled,
) -> Result<(), Failure> {
    let Plan { encoder, extension } = *plan;
    let mut c = command(&tools.ffmpeg, &tools.home);
    c.args(["-nostdin", "-v", "error", "-y", "-threads", "1"]);
    let start = piece.map(|p| p.start).filter(|start| *start > 0.0);
    let start = start.map(|start| ["-ss".to_owned(), format!("{start:.3}")]);
    // In front, nothing before it is decoded. But then, copied sound would begin too early.
    let (before, after) = if encoder == Encoder::Copy { (None, start) } else { (start, None) };
    c.args(before.into_iter().flatten()).arg("-i").arg(file).args(after.into_iter().flatten());
    if let Some(piece) = piece {
        c.args(["-t", &format!("{:.3}", piece.length)]);
    }
    // A picture or a video in the file is no sound.
    c.args(["-map", "0:a:0", "-map_metadata", "-1", "-map_chapters", "-1", "-threads", "1"]);
    match encoder {
        Encoder::Copy => {
            c.args(["-c:a", "copy"]);
        }
        Encoder::To(encoder, quality) => {
            c.args(["-c:a", encoder, "-b:a", &format!("{quality}k")]);
        }
        Encoder::Flac => {
            c.args(["-c:a", "flac"]);
            // More would only keep the rounding of what was lost already.
            if !matches!(sound.codec.as_str(), "alac" | "wavpack" | "ape") {
                c.args(["-sample_fmt", "s16"]);
            }
        }
    }
    if encoder != Encoder::Copy && sound.channels > 2 {
        c.args(["-ac", "2"]);
    }
    if extension == "m4a" {
        c.args(["-movflags", "+faststart"]);
    }
    c.arg(out);
    run(c, CONVERT, &tools.memory, cancelled, &mut |_| {}).map_err(|e| {
        let mut failure = bad(e, file);
        if failure.message.contains("opening encoder") {
            // Another copy of the file would not change that.
            failure.kind = FailureKind::Internal;
        }
        failure
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sound(codec: &str, bitrate: Option<f64>) -> Sound {
        let codec = codec.to_owned();
        Sound { codec, bitrate, channels: 2, duration: None, efficient: false }
    }

    #[test]
    fn nothing_is_converted_without_need() {
        use Encoder::{Copy, To};
        use Format::*;
        for (codec, bitrate, format, quality, encoder, extension) in [
            ("opus", Some(134.0), Original, 192, Copy, "opus"),
            ("aac", Some(129.0), Original, 192, Copy, "m4a"),
            ("mp3", None, Original, 192, Copy, "mp3"),
            ("vorbis", None, Original, 128, Copy, "ogg"),
            ("wmav2", None, Original, 128, To("libopus", 192), "opus"),
            ("pcm_s16le", None, Original, 128, To("libopus", 192), "opus"),
            ("mp3", Some(128.0), Mp3, 320, Copy, "mp3"),
            ("mp3", Some(211.0), Mp3, 192, Copy, "mp3"),
            ("mp3", Some(212.0), Mp3, 192, To("libmp3lame", 192), "mp3"),
            ("mp3", None, Mp3, 192, To("libmp3lame", 192), "mp3"),
            ("opus", Some(134.0), Mp3, 256, To("libmp3lame", 256), "mp3"),
            ("aac", Some(129.0), M4a, 128, Copy, "m4a"),
            ("opus", Some(134.0), M4a, 192, To("aac", 192), "m4a"),
            ("opus", Some(134.0), Opus, 128, Copy, "opus"),
            ("aac", Some(129.0), Ogg, 128, To("libvorbis", 128), "ogg"),
            ("flac", Some(900.0), Flac, 128, Copy, "flac"),
            ("opus", Some(134.0), Flac, 128, Encoder::Flac, "flac"),
        ] {
            let plan = plan(&sound(codec, bitrate), format, quality);
            assert_eq!(plan, Plan { encoder, extension }, "{codec} {bitrate:?} {format:?}");
        }
        let efficient = Sound { efficient: true, ..sound("aac", Some(64.0)) };
        assert_eq!(plan(&efficient, Original, 128).extension, "opus");
        assert_eq!(plan(&efficient, M4a, 128).encoder, To("aac", 128));
    }

    #[test]
    fn only_much_that_is_missing_counts() {
        assert!(!too_short(27.5, 30.0));
        assert!(too_short(26.0, 30.0));
        assert!(!too_short(275.0, 300.0));
        assert!(too_short(269.0, 300.0));
        assert!(!too_short(400.0, 300.0));
    }
}
