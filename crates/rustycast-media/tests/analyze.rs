use std::f32::consts::PI;
use std::path::{Path, PathBuf};
use std::process::Command;

use rustycast_media::*;

const RATE: usize = 48_000;

fn write(dir: &Path, name: &str, mono: &[f32]) -> PathBuf {
    let path = dir.join(name);
    let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0".to_vec();
    wav.extend((RATE as u32).to_le_bytes());
    wav.extend((RATE as u32 * 4).to_le_bytes());
    wav.extend(b"\x04\0\x10\0data");
    wav.extend((mono.len() as u32 * 4).to_le_bytes());
    wav.extend(mono.iter().flat_map(|x| [((x * 32767.0) as i16).to_le_bytes(); 2].concat()));
    std::fs::write(&path, wav).unwrap();
    path
}

/// A melody that depends on `seed`: different seeds are different songs.
fn song(seed: u32, secs: f32) -> Vec<f32> {
    let mut random = seed.wrapping_mul(2_654_435_761) | 1;
    let notes: Vec<[f32; 3]> = (0..(secs * 4.0) as usize + 1)
        .map(|_| {
            [0, 1, 2].map(|octave| {
                random ^= random << 13;
                random ^= random >> 17;
                random ^= random << 5;
                220.0 * 2f32.powf((random % 12) as f32 / 12.0 + octave as f32)
            })
        })
        .collect();
    (0..(secs * RATE as f32) as usize)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            notes[(t * 4.0) as usize].iter().map(|f| 0.15 * (2.0 * PI * f * t).sin()).sum()
        })
        .collect()
}

fn silence(secs: f32) -> Vec<f32> {
    vec![0.0; (secs * RATE as f32) as usize]
}

fn run(path: &Path) -> Analysis {
    analyze(path, || false).unwrap()
}

fn close(a: f64, b: f64, tolerance: f64, what: &str) {
    assert!((a - b).abs() <= tolerance, "{what}: {a} instead of {b}");
}

#[test]
fn silence_is_cut_and_cold_endings_get_a_short_overlap() {
    let dir = tempfile::tempdir().unwrap();
    let a = run(&write(dir.path(), "a.wav", &[silence(2.0), song(1, 30.0), silence(5.0)].concat()));
    close(a.duration, 37.0, 0.01, "duration");
    close(a.cue_in, 1.96, 0.05, "cue in");
    close(a.cue_out, 32.2, 0.05, "cue out");
    close(a.mix_at, 31.9, 0.05, "mix point");
    assert_eq!(a.waveform.len(), WAVEFORM_POINTS);
    assert_eq!((a.waveform[10], a.waveform[990]), (0, 0));
    assert!(a.waveform[500] > 50);
}

#[test]
fn fade_outs_are_mixed_over() {
    let dir = tempfile::tempdir().unwrap();
    let mut audio = song(2, 40.0);
    let start = 30 * RATE;
    for (i, x) in audio[start..].iter_mut().enumerate() {
        // 60 dB in ten seconds.
        *x *= 10f32.powf(-3.0 * i as f32 / (10 * RATE) as f32);
    }
    let a = run(&write(dir.path(), "a.wav", &audio));
    // 8 dB down after 1.3 s, 40 dB down after 6.7 s.
    close(a.mix_at, 31.4, 0.4, "mix point");
    close(a.cue_out, 36.9, 0.5, "cue out");
}

#[test]
fn quiet_passages_in_the_middle_do_not_end_a_track() {
    let dir = tempfile::tempdir().unwrap();
    let audio = [song(3, 20.0), silence(8.0), song(4, 20.0)].concat();
    let a = run(&write(dir.path(), "a.wav", &audio));
    assert!(a.mix_at > 47.0 && a.cue_out > 47.9, "{} {}", a.mix_at, a.cue_out);
}

#[test]
fn loudness_is_measured_correctly() {
    let dir = tempfile::tempdir().unwrap();
    // By definition a stereo 997 Hz sine at -20 dBFS peak has -20 LUFS.
    let tone: Vec<f32> =
        (0..10 * RATE).map(|i| 0.1 * (2.0 * PI * 997.0 * i as f32 / RATE as f32).sin()).collect();
    let a = run(&write(dir.path(), "a.wav", &tone));
    close(a.lufs.unwrap() as f64, -20.0, 0.1, "loudness");
    close(a.true_peak_db as f64, -20.0, 0.1, "true peak");
}

#[test]
fn silent_and_tiny_files_are_harmless() {
    let dir = tempfile::tempdir().unwrap();
    let a = run(&write(dir.path(), "a.wav", &silence(3.0)));
    assert_eq!((a.lufs, a.cue_in), (None, 0.0));
    let a = run(&write(dir.path(), "b.wav", &song(1, 0.05)));
    assert!(a.cue_in <= a.mix_at && a.mix_at <= a.cue_out && a.cue_out <= a.duration + 1e-9);
    assert!(analyze(&dir.path().join("missing.mp3"), || false).is_err());
    let long = write(dir.path(), "c.wav", &song(1, 5.0));
    assert!(matches!(analyze(&long, || true), Err(AnalysisError::Cancelled)));
}

#[test]
fn the_same_recording_is_found_in_other_formats() {
    let dir = tempfile::tempdir().unwrap();
    let original = write(dir.path(), "a.wav", &song(5, 60.0));
    let mut index = FingerprintIndex::default();
    let mut prints = std::collections::HashMap::new();
    for seed in 10..30 {
        let other = write(dir.path(), "other.wav", &song(seed, 60.0));
        let print = run(&other).fingerprint;
        index.add(seed as i64, &print);
        prints.insert(seed as i64, print);
    }
    let find = |index: &FingerprintIndex,
                prints: &std::collections::HashMap<i64, Vec<u32>>,
                print: &[u32]| {
        let mut found = index.candidates(print);
        found.retain(|id| similarity(print, &prints[id]) >= FingerprintIndex::SAME);
        found
    };
    let print = run(&original).fingerprint;
    assert!(find(&index, &prints, &print).is_empty(), "different songs must not match");
    index.add(1, &print);
    prints.insert(1, print);

    let shifted: Vec<f32> =
        [silence(1.5), song(5, 58.0)].concat().iter().map(|x| x * 0.5).collect();
    let shifted = write(dir.path(), "shifted.wav", &shifted);
    let found = find(&index, &prints, &run(&shifted).fingerprint);
    assert_eq!(found, [1], "quieter copy with leading silence");

    if ffmpeg_available() {
        let mp3 = dir.path().join("a.mp3");
        let ok = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-y", "-i"])
            .arg(&original)
            .args(["-b:a", "96k"])
            .arg(&mp3)
            .status()
            .unwrap();
        assert!(ok.success());
        assert_eq!(find(&index, &prints, &run(&mp3).fingerprint), [1], "MP3 copy");
    }
    assert_ne!(content_hash(&original).unwrap(), content_hash(&shifted).unwrap());
}
