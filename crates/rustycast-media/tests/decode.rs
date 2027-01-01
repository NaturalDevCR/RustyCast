use std::f32::consts::PI;
use std::path::{Path, PathBuf};
use std::process::Command;

use rustycast_media::*;

const SECS: f32 = 3.0;
/// Made with oggenc, because many ffmpeg builds have no usable Vorbis encoder.
const VORBIS: &[u8] = include_bytes!("fixtures/tone.ogg");

fn write_wav(path: &Path, rate: u32, channels: u16, frames: impl Iterator<Item = Vec<f32>>) {
    let data: Vec<u8> =
        frames.flatten().flat_map(|x| ((x * 32767.0).round() as i16).to_le_bytes()).collect();
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend((36 + data.len() as u32).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(channels.to_le_bytes());
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * channels as u32 * 2).to_le_bytes());
    wav.extend((channels * 2).to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend((data.len() as u32).to_le_bytes());
    wav.extend(data);
    std::fs::write(path, wav).unwrap();
}

/// 1 kHz on the left and 2 kHz on the right, so that swapped channels are noticed.
fn tone(dir: &Path, rate: u32) -> PathBuf {
    let path = dir.join(format!("tone{rate}.wav"));
    let at = |f: f32, i: usize| 0.5 * (2.0 * PI * f * i as f32 / rate as f32).sin();
    write_wav(
        &path,
        rate,
        2,
        (0..(SECS * rate as f32) as usize).map(|i| vec![at(1e3, i), at(2e3, i)]),
    );
    path
}

fn decode(path: &Path) -> Result<Vec<f32>, DecodeError> {
    let mut decoder = Decoder::open(path)?;
    let mut out = Vec::new();
    while decoder.read(&mut out)? {}
    Ok(out)
}

/// Amplitude of one frequency in one channel, ignoring the edges.
fn amplitude(audio: &[f32], channel: usize, freq: f32) -> f32 {
    let x: Vec<f32> = audio.iter().skip(channel).step_by(2).copied().collect();
    let x = &x[24_000..72_000];
    let (mut re, mut im) = (0.0f64, 0.0f64);
    for (i, v) in x.iter().enumerate() {
        let w = 2.0 * std::f64::consts::PI * freq as f64 * i as f64 / 48_000.0;
        re += *v as f64 * w.cos();
        im += *v as f64 * w.sin();
    }
    (2.0 * (re * re + im * im).sqrt() / x.len() as f64) as f32
}

fn check_tone(audio: &[f32], tolerance_ms: f32, what: &str) {
    let ms = audio.len() as f32 / 2.0 / 48.0;
    assert!((ms - SECS * 1000.0).abs() <= tolerance_ms, "{what}: lasts {ms} ms");
    for (channel, freq) in [(0, 1e3), (1, 2e3)] {
        let a = amplitude(audio, channel, freq);
        assert!((a - 0.5).abs() < 0.02, "{what}: channel {channel} has amplitude {a}");
        let other = amplitude(audio, 1 - channel, freq);
        assert!(other < 0.02, "{what}: {freq} Hz leaks into the other channel ({other})");
    }
}

#[test]
fn any_sample_rate_keeps_length_pitch_and_level() {
    let dir = tempfile::tempdir().unwrap();
    for rate in [8_000, 22_050, 32_000, 44_100, 48_000, 88_200, 96_000, 192_000] {
        check_tone(&decode(&tone(dir.path(), rate)).unwrap(), 0.1, &format!("{rate} Hz"));
    }
}

#[test]
fn resampling_is_aligned_and_clean() {
    let dir = tempfile::tempdir().unwrap();
    let audio = decode(&tone(dir.path(), 44_100)).unwrap();
    let worst = (24_000..100_000)
        .map(|i| (audio[i * 2] - 0.5 * (2.0 * PI * ((i % 48) as f32) / 48.0).sin()).abs())
        .fold(0.0, f32::max);
    assert!(worst < 1e-3, "differs from the ideal tone by {worst}");
}

#[test]
fn mono_and_surround_become_stereo() {
    let dir = tempfile::tempdir().unwrap();
    let mono = dir.path().join("mono.wav");
    write_wav(&mono, 48_000, 1, (0..4_800).map(|i| vec![(i as f32 / 10.0).sin() * 0.5]));
    let audio = decode(&mono).unwrap();
    assert_eq!(audio.len(), 9_600);
    assert!(audio.chunks_exact(2).all(|f| f[0] == f[1]));

    let surround = dir.path().join("surround.wav");
    write_wav(&surround, 48_000, 6, (0..4_800).map(|_| vec![0.0, 0.0, 0.5, 0.9, 0.0, 0.0]));
    let audio = decode(&surround).unwrap();
    let minus_3_db = std::f32::consts::FRAC_1_SQRT_2;
    let expected = 0.5 * minus_3_db / (1.0 + 2.0 * minus_3_db);
    assert!(audio.iter().all(|x| (x - expected).abs() < 1e-3), "centre on both sides, no LFE");
}

#[test]
fn common_formats_decode_correctly() {
    if !ffmpeg_available() {
        eprintln!("skipped: ffmpeg is needed to create the samples");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let source = tone(dir.path(), 44_100);
    let formats: &[(&str, &[&str])] = &[
        ("cbr.mp3", &["-c:a", "libmp3lame", "-b:a", "192k"]),
        ("vbr.mp3", &["-c:a", "libmp3lame", "-q:a", "2"]),
        ("a.flac", &[]),
        ("hires.flac", &["-ar", "96000", "-sample_fmt", "s32"]),
        ("a.aiff", &[]),
        ("aac.m4a", &["-c:a", "aac", "-b:a", "192k"]),
        ("alac.m4a", &["-c:a", "alac"]),
        ("raw.aac", &["-c:a", "aac", "-b:a", "192k"]),
        ("a.opus", &["-c:a", "libopus", "-b:a", "160k"]),
        ("a.wma", &["-c:a", "wmav2", "-b:a", "192k"]),
        ("a.wv", &[]),
        // The wrong extension must not matter.
        ("flac-in-disguise.mp3", &["-c:a", "flac", "-f", "flac"]),
    ];
    let mut tested = 0;
    for (name, options) in formats {
        let path = dir.path().join(name);
        let made = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-y", "-i"])
            .arg(&source)
            .args(*options)
            .arg(&path)
            .status()
            .unwrap();
        if !made.success() {
            eprintln!("skipped {name}: this ffmpeg cannot create it");
            continue;
        }
        let audio = decode(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        // Encoders without gapless information add some padding.
        check_tone(&audio, 80.0, name);
        tested += 1;
    }
    assert!(tested >= 6, "only {tested} formats could be tested");
}

/// Something that is different at every moment, so that even one missing sample is noticed.
fn sweep(path: &Path, rate: u32, secs: f32) {
    let mut noise = 1u32;
    let mut low = 0.0f32;
    let mut phase = 0.0f32;
    let frames = (secs * rate as f32) as usize;
    write_wav(
        path,
        rate,
        2,
        (0..frames).map(|i| {
            noise ^= noise << 13;
            noise ^= noise >> 17;
            noise ^= noise << 5;
            low += 0.2 * (noise as f32 / u32::MAX as f32 - 0.5 - low);
            let freq = 200.0 + 1800.0 * i as f32 / frames as f32;
            phase = (phase + freq / rate as f32).fract();
            let tone = 0.3 * (2.0 * PI * phase).sin();
            vec![tone + 0.5 * low, 0.7 * tone - 0.5 * low]
        }),
    );
}

#[test]
fn a_jump_lands_on_the_same_samples() {
    let dir = tempfile::tempdir().unwrap();
    let mut files = Vec::new();
    for rate in [44_100, 48_000, 96_000] {
        let path = dir.path().join(format!("{rate}.wav"));
        sweep(&path, rate, 20.0);
        files.push((path, 1e-5));
    }
    let source = files[0].0.clone();
    let formats: &[(&str, &[&str], f32)] = &[
        ("cbr.mp3", &["-c:a", "libmp3lame", "-b:a", "192k"], 1e-3),
        ("vbr.mp3", &["-c:a", "libmp3lame", "-q:a", "2"], 1e-3),
        ("plain.mp3", &["-c:a", "libmp3lame", "-b:a", "128k", "-write_xing", "0"], 1e-3),
        ("a.flac", &[], 1e-5),
        ("a.aiff", &[], 1e-5),
        // AAC replaces noise by other noise, which is never the same. One sample too early or too
        // late would be a difference of 0.08.
        ("aac.m4a", &["-c:a", "aac", "-b:a", "192k"], 0.03),
        ("alac.m4a", &["-c:a", "alac"], 1e-5),
        ("raw.aac", &["-c:a", "aac", "-b:a", "192k"], 0.03),
        ("a.ogg", &["-c:a", "vorbis", "-strict", "-2", "-b:a", "192k"], 1e-3),
        ("a.opus", &["-c:a", "libopus", "-b:a", "160k"], 1e-2),
    ];
    for (name, options, tolerance) in formats.iter().filter(|_| ffmpeg_available()) {
        let path = dir.path().join(name);
        let made = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-y", "-i"])
            .arg(&source)
            .args(*options)
            .arg(&path)
            .status()
            .unwrap();
        if made.success() {
            files.push((path, *tolerance));
        }
    }
    // Cut out of a longer one: the first packets refer to others that are missing.
    if let Ok(whole) = std::fs::read(dir.path().join("plain.mp3")) {
        let path = dir.path().join("cut.mp3");
        std::fs::write(&path, &whole[whole.len() / 5..]).unwrap();
        files.push((path, 1e-3));
    }
    for (path, tolerance) in files {
        let name = path.file_name().unwrap().to_string_lossy();
        let whole = decode(&path).unwrap();
        for frame in [300_001u64, 480_000, 700_123] {
            let (mut decoder, start) = Decoder::open_near(&path, frame).unwrap();
            let mut out = Vec::new();
            while decoder.read(&mut out).unwrap() {}
            let skip = (frame - start) as usize * 2;
            let expected = &whole[frame as usize * 2..];
            let worst =
                out[skip..].iter().zip(expected).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(start > frame - 48_000 && start <= frame, "{name} begins at {start}");
            assert_eq!(out.len() - skip, expected.len(), "{name}");
            assert!(worst < tolerance, "{name} at {frame} differs by {worst}");
        }
        // Too early to be worth it, or not there at all.
        for frame in [0, 20_000, u64::MAX / 2] {
            assert_eq!(Decoder::open_near(&path, frame).unwrap().1, 0, "{name} at {frame}");
        }
    }
}

#[test]
fn vorbis_decodes_correctly() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.ogg");
    std::fs::write(&path, VORBIS).unwrap();
    check_tone(&decode(&path).unwrap(), 1.0, "vorbis");
}

#[test]
fn bad_files_give_errors_instead_of_panics() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, data: &[u8]| {
        let path = dir.path().join(name);
        std::fs::write(&path, data).unwrap();
        path
    };
    let garbage: Vec<u8> =
        (0..50_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    for (name, data) in [
        ("empty.mp3", &[][..]),
        ("garbage.mp3", &garbage),
        ("garbage.flac", &garbage),
        ("text.wav", b"hello"),
    ] {
        assert!(decode(&write(name, data)).is_err(), "{name} must be rejected");
    }
    assert!(matches!(decode(&dir.path().join("missing.mp3")), Err(DecodeError::Io(_))));
    assert!(decode(dir.path()).is_err(), "a folder is not a track");
}

#[test]
fn truncated_files_play_what_is_there() {
    let dir = tempfile::tempdir().unwrap();
    let path = tone(dir.path(), 48_000);
    let data = std::fs::read(&path).unwrap();
    std::fs::write(&path, &data[..data.len() / 2]).unwrap();
    let secs = decode(&path).unwrap().len() as f32 / 96_000.0;
    assert!((secs - SECS / 2.0).abs() < 0.1, "got {secs} s");
}

const PNG: &[u8] =
    b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89";

#[test]
fn tags_and_artwork_round_trip_and_keep_foreign_tags() {
    if !ffmpeg_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let source = tone(dir.path(), 44_100);
    for name in ["t.mp3", "t.flac", "t.m4a", "t.ogg", "t.opus"] {
        let path = dir.path().join(name);
        if name == "t.ogg" {
            std::fs::write(&path, VORBIS).unwrap();
        } else {
            let made = Command::new("ffmpeg")
                .args(["-nostdin", "-v", "error", "-y", "-i"])
                .arg(&source)
                .args(["-metadata", "title=Old", "-metadata", "composer=Somebody", "-b:a", "192k"])
                .arg(&path)
                .status()
                .unwrap();
            if !made.success() {
                continue;
            }
        }
        let edit = TagEdit {
            title: Some("Canción\nnueva".into()),
            artist: Some("Ártista".into()),
            year: Some("1999".into()),
            ..Default::default()
        };
        Tags::write_numbered(&path, &edit, Some(7)).unwrap();
        Tags::write_artwork(&path, Some(PNG.to_vec())).unwrap();
        let tags = Tags::read(&path).unwrap();
        assert_eq!(tags.title.as_deref(), Some("Canción nueva"), "{name}");
        assert_eq!(tags.artist.as_deref(), Some("Ártista"), "{name}");
        assert_eq!(tags.year, Some(1999), "{name}");
        assert!(tags.has_artwork, "{name}");
        assert_eq!(Tags::artwork(&path).unwrap().unwrap().mime, "image/png");
        let probe = Command::new("ffprobe")
            .args(["-v", "error", "-show_entries", "format_tags:stream_tags", "-of", "compact"])
            .arg(&path)
            .output()
            .unwrap();
        let probe = String::from_utf8_lossy(&probe.stdout).to_lowercase();
        assert!(probe.contains("somebody"), "{name} lost its composer");
        assert!(probe.contains("track=7"), "{name}: {probe}");
        check_tone(&decode(&path).unwrap(), 80.0, name);

        Tags::write(&path, &TagEdit { title: Some(String::new()), ..Default::default() }).unwrap();
        Tags::write_artwork(&path, None).unwrap();
        let tags = Tags::read(&path).unwrap();
        assert_eq!((tags.title, tags.has_artwork), (None, false), "{name}");
    }
    let html = Tags::write_artwork(&source, Some(b"<html>".to_vec()));
    assert!(matches!(html, Err(TagError::NotAnImage)));
    let leftovers = std::fs::read_dir(dir.path())
        .unwrap()
        .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with(".rustycast"));
    assert_eq!(leftovers.count(), 0);
}

#[test]
fn names_are_guessed_from_files() {
    let guess = |s: &str| Tags::guess_from_name(Path::new(s));
    assert_eq!(guess("/m/Queen - Innuendo.mp3"), (Some("Queen".into()), "Innuendo".into()));
    assert_eq!(guess("03 - Queen - Innuendo.mp3"), (Some("Queen".into()), "Innuendo".into()));
    assert_eq!(guess("07. Some_Song.flac"), (None, "Some Song".into()));
    assert_eq!(guess("99 Luftballons.mp3"), (None, "99 Luftballons".into()));
    assert_eq!(guess("1979.mp3"), (None, "1979".into()));
}

#[test]
fn tempo_and_key_are_read_from_tags() {
    use lofty::config::WriteOptions;
    use lofty::tag::{ItemKey, Tag, TagExt, TagType};

    if !ffmpeg_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let cases = [
        ("a.mp3", TagType::Id3v2, ItemKey::IntegerBpm, "124", "Am", Some(124.0), Some("8A")),
        (
            "a.flac",
            TagType::VorbisComments,
            ItemKey::Bpm,
            "123.97",
            "12B",
            Some(123.97),
            Some("12B"),
        ),
        ("a.m4a", TagType::Mp4Ilst, ItemKey::Bpm, "99,5", "1m", Some(99.5), Some("8A")),
        ("b.mp3", TagType::Id3v2, ItemKey::IntegerBpm, "0", "unknown", None, None),
    ];
    for (name, kind, item, bpm, key, expected_bpm, expected_key) in cases {
        let path = dir.path().join(name);
        let made = std::process::Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "sine=duration=1"])
            .arg(&path)
            .status()
            .unwrap();
        assert!(made.success());
        let mut tag = Tag::new(kind);
        tag.insert_text(item, bpm.into());
        tag.insert_text(ItemKey::InitialKey, key.into());
        tag.save_to_path(&path, WriteOptions::default()).unwrap();
        let tags = Tags::read(&path).unwrap();
        assert_eq!(tags.bpm, expected_bpm, "{name}");
        assert_eq!(tags.key.map(|k| k.to_string()).as_deref(), expected_key, "{name}");

        // Editing other tags keeps them.
        let edit = TagEdit { title: Some("New".into()), ..Default::default() };
        Tags::write(&path, &edit).unwrap();
        let after = Tags::read(&path).unwrap();
        assert_eq!(after.bpm, expected_bpm, "{name}");
        assert_eq!(after.key.map(|k| k.to_string()).as_deref(), expected_key, "{name}");
    }
}

#[test]
fn a_wrong_tempo_in_a_tag_does_not_hide_a_right_one() {
    use lofty::config::WriteOptions;
    use lofty::tag::{ItemKey, Tag, TagExt, TagType};

    if !ffmpeg_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let song = |name: &str| {
        let path = dir.path().join(name);
        let made = std::process::Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "sine=duration=1"])
            .arg(&path)
            .status()
            .unwrap();
        assert!(made.success());
        path
    };
    let save = |path: &Path, kind, items: &[(ItemKey, &str)]| {
        let mut tag = Tag::new(kind);
        for (item, text) in items {
            tag.insert_text(*item, (*text).into());
        }
        tag.save_to_path(path, WriteOptions::default()).unwrap();
    };

    // Both fields of one tag.
    let both = song("both.m4a");
    save(&both, TagType::Mp4Ilst, &[(ItemKey::Bpm, "0"), (ItemKey::IntegerBpm, "124")]);
    assert_eq!(Tags::read(&both).unwrap().bpm, Some(124.0));

    // The main tag of the file says nothing usable, another one does: an ID3 tag in front of the
    // stream, which some programs write into FLAC files.
    let second = song("second.flac");
    save(&second, TagType::VorbisComments, &[(ItemKey::Bpm, "999")]);
    let mut id3 = b"ID3\x03\0\0\0\0\0\x0eTBPM\0\0\0\x04\0\0\x00140".to_vec();
    id3.extend(std::fs::read(&second).unwrap());
    std::fs::write(&second, id3).unwrap();
    assert_eq!(Tags::read(&second).unwrap().bpm, Some(140.0));

    // The limits, and two decimals.
    let limits = song("limits.flac");
    for (text, expected) in [
        ("20", Some(20.0)),
        ("300", Some(300.0)),
        ("19.99", None),
        ("300.01", None),
        ("123.456", Some(123.46)),
        ("NaN", None),
    ] {
        save(&limits, TagType::VorbisComments, &[(ItemKey::Bpm, text)]);
        assert_eq!(Tags::read(&limits).unwrap().bpm, expected, "{text}");
    }
}

#[test]
fn the_whole_number_tempo_of_an_m4a_is_read() {
    if !ffmpeg_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.m4a");
    let made = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "sine=duration=1"])
        .args(["-metadata", "tmpo=128"])
        .arg(&path)
        .status()
        .unwrap();
    assert!(made.success());
    assert_eq!(Tags::read(&path).unwrap().bpm, Some(128.0));

    // Editing other tags keeps it.
    let edit = TagEdit { title: Some("New".into()), ..Default::default() };
    Tags::write(&path, &edit).unwrap();
    assert_eq!(Tags::read(&path).unwrap().bpm, Some(128.0));
}

#[test]
fn a_file_says_how_good_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let wav = SoundInfo::read(&tone(dir.path(), 44_100)).unwrap();
    let expected = SoundInfo {
        format: "WAV".into(),
        bitrate: Some(1411),
        sample_rate: Some(44_100),
        bit_depth: Some(16),
        channels: Some(2),
        lossless: Some(true),
    };
    assert_eq!(wav, expected);
    let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/tone.ogg");
    let ogg = SoundInfo::read(Path::new(fixture)).unwrap();
    assert_eq!((&ogg.format[..], ogg.lossless, ogg.bit_depth), ("Vorbis", Some(false), None));

    // Nothing is known about these, but the extension.
    let strange = dir.path().join("a.wma");
    std::fs::write(&strange, "no sound").unwrap();
    let info = SoundInfo::read(&strange).unwrap();
    assert_eq!(info, SoundInfo { format: "WMA".into(), ..Default::default() });
    assert!(SoundInfo::read(&dir.path().join("gone.mp3")).is_err());
}
