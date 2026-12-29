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

/// A drum on every beat, after `lead` seconds of silence.
fn drums(bpm: f32, lead: f32, secs: f32) -> Vec<f32> {
    let period = 60.0 / bpm;
    let beat = |i: usize| {
        let t = (i as f32 / RATE as f32) % period;
        0.8 * (-30.0 * t).exp() * (2.0 * PI * 60.0 * t).sin()
            + 0.3 * (-200.0 * t).exp() * (2.0 * PI * 3000.0 * t).sin()
    };
    [silence(lead), (0..(secs * RATE as f32) as usize).map(beat).collect()].concat()
}

/// Chords of two seconds with some overtones. Notes are semitones from the A at 220 Hz.
fn chords(progression: &[[i32; 3]], secs: f32) -> Vec<f32> {
    (0..(secs * RATE as f32) as usize)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let chord = progression[(t / 2.0) as usize % progression.len()];
            let tone = |note: i32| {
                let hz = 220.0 * 2f32.powf(note as f32 / 12.0);
                (1..4).map(|n| (2.0 * PI * hz * n as f32 * t).sin() / (n * n) as f32).sum::<f32>()
            };
            // The lowest note is the root and is also heard an octave below.
            0.1 * (chord.iter().map(|n| tone(*n)).sum::<f32>() + tone(chord[0] - 12))
        })
        .collect()
}

fn rhythm(path: &Path) -> Rhythm {
    detect_rhythm(path, || false).unwrap()
}

#[test]
fn the_tempo_of_a_drum_is_found() {
    let dir = tempfile::tempdir().unwrap();
    for bpm in [90.0, 120.0, 174.0] {
        let found = rhythm(&write(dir.path(), "a.wav", &drums(bpm, 0.0, 40.0))).bpm.unwrap();
        let right = [0.5, 1.0, 2.0].iter().any(|n| (found / (bpm as f64 * n) - 1.0).abs() < 0.02);
        assert!(right, "{found} instead of {bpm}");
    }
}

#[test]
fn beats_are_counted_from_the_start_of_the_file() {
    let dir = tempfile::tempdir().unwrap();
    // The drum falls 0.2 s after every half second. Cutting off the silence would move it.
    let found = rhythm(&write(dir.path(), "a.wav", &drums(120.0, 3.2, 40.0)));
    let beats = found.grid.beats(43.2).into_iter().map(|b| b.time);
    let beats: Vec<f32> = beats.filter(|b| (5.0..40.0).contains(b)).collect();
    assert!(beats.len() > 20, "{}", beats.len());
    let on_time = beats.iter().filter(|b| ((*b - 0.2 + 0.25) % 0.5 - 0.25).abs() < 0.06).count();
    assert!(on_time * 10 >= beats.len() * 9, "{on_time} of {}", beats.len());
}

#[test]
fn the_key_of_simple_chords_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let minor = chords(&[[0, 3, 7], [5, 8, 12], [7, 11, 14], [0, 3, 7]], 40.0);
    let major = chords(&[[3, 7, 10], [8, 12, 15], [10, 14, 17], [3, 7, 10]], 40.0);
    for (audio, name) in [(minor, "8A"), (major, "8B")] {
        let found = rhythm(&write(dir.path(), "a.wav", &audio)).key.unwrap();
        let expected = MusicalKey::parse(name).unwrap();
        assert!(expected.compatible().contains(&found), "{found} instead of {name}");
    }
}

#[test]
fn what_has_no_tempo_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let jingle = write(dir.path(), "a.wav", &drums(120.0, 0.0, 20.0));
    assert_eq!(rhythm(&jingle), Rhythm::default());
    let set = write(dir.path(), "b.wav", &drums(120.0, 0.0, 601.0));
    assert_eq!(rhythm(&set), Rhythm::default());
    let nothing = rhythm(&write(dir.path(), "c.wav", &silence(40.0)));
    assert_eq!((nothing.bpm, nothing.key, nothing.grid.anchors().len()), (None, None, 0));
    let song = write(dir.path(), "d.wav", &drums(120.0, 0.0, 40.0));
    assert!(matches!(detect_rhythm(&song, || true), Err(AnalysisError::Cancelled)));
}

#[test]
fn one_pass_finds_the_tempo_as_well() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(dir.path(), "a.wav", &drums(120.0, 0.0, 40.0));
    let a = run(&path);
    assert!(a.rhythm.bpm.is_some());
    assert_eq!(a.rhythm, rhythm(&path));
    assert_eq!(run(&write(dir.path(), "b.wav", &silence(40.0))).rhythm, Rhythm::default());
}

#[test]
fn recordings_are_measured_over_time() {
    let dir = tempfile::tempdir().unwrap();
    let audio = [song(1, 20.0), silence(2.0), song(2, 20.05)].concat();
    let path = write(dir.path(), "a.wav", &audio);
    let mut heard = 0.0;
    let m = measure(&path, || false, |seconds| heard = seconds).unwrap();
    close(m.duration, 42.05, 0.01, "duration");
    assert_eq!(m.steps.len(), 421);
    close(heard, 42.0, 0.1, "progress");
    let loudness = f64::from(m.lufs.unwrap());
    close(loudness, f64::from(run(&path).lufs.unwrap()), 0.1, "loudness");
    assert!(m.steps[201..219].iter().all(|l| f64::from(*l) < loudness - 40.0));
    assert!(m.steps[5..199].iter().all(|l| f64::from(*l) > loudness - 15.0));
    assert!(matches!(measure(&path, || true, |_| {}), Err(AnalysisError::Cancelled)));
    let silent = write(dir.path(), "b.wav", &silence(3.0));
    assert_eq!(measure(&silent, || false, |_| {}).unwrap().lufs, None);
}

/// Kick, snare and hats over chords at 120 BPM.
fn band(secs: f32) -> Vec<f32> {
    let mut seed = 77u32;
    let chords = chords(&[[0, 3, 7], [5, 8, 12]], secs);
    let play = |(i, chord): (usize, f32)| {
        let t = i as f32 / RATE as f32;
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = seed as i32 as f32 / i32::MAX as f32;
        let kick = 0.4 * (-12.0 * (t % 0.5)).exp() * (2.0 * PI * 60.0 * t).sin();
        let snare = 0.25 * (-15.0 * ((t + 0.5) % 1.0)).exp() * noise;
        let hats = 0.12 * (-25.0 * (t % 0.125)).exp() * noise;
        chord * 0.5 + kick + snare + hats
    };
    chords.into_iter().enumerate().map(play).collect()
}

#[test]
fn a_band_has_more_energy_than_long_chords() {
    let dir = tempfile::tempdir().unwrap();
    let calm = chords(&[[0, 3, 7], [5, 8, 12]], 40.0);
    let quiet: Vec<f32> = calm.iter().map(|x| x * 0.3).collect();
    let beat = band(40.0);
    let energy = |name: &str, audio: &[f32]| rhythm(&write(dir.path(), name, audio)).energy;

    let (soft, hard) = (energy("a.wav", &calm).unwrap(), energy("b.wav", &beat).unwrap());
    assert!(hard.whole > soft.whole + 2.5, "{soft:?} {hard:?}");
    for e in [soft, hard] {
        let all = [e.whole, e.start, e.end];
        assert!(all.iter().all(|v| (1.0..=10.0).contains(v) && (v - e.whole).abs() < 0.5), "{e:?}");
    }

    // The station plays every song at the same loudness.
    let turned_down: Vec<f32> = beat.iter().map(|x| x * 0.2).collect();
    let same = energy("c.wav", &turned_down).unwrap();
    assert!((same.whole - hard.whole).abs() < 0.3, "{same:?} {hard:?}");

    // Silence around the song and a soft beginning.
    let grows = [silence(5.0), quiet, beat, silence(5.0)].concat();
    let e = energy("d.wav", &grows).unwrap();
    assert!(e.start < e.end - 2.5, "{e:?}");
    assert!(e.start <= e.whole && e.whole <= e.end, "{e:?}");
    assert_eq!(energy("e.wav", &silence(40.0)), None);
    assert_eq!(energy("f.wav", &drums(120.0, 0.0, 20.0)), None);
}

#[test]
fn an_instrumental_intro_has_a_stronger_alternative_on_the_beat() {
    let dir = tempfile::tempdir().unwrap();
    let intro: Vec<_> =
        chords(&[[0, 3, 7], [5, 8, 12]], 32.).into_iter().map(|v| v * 0.15).collect();
    let song = [intro, band(80.)].concat();
    let r = rhythm(&write(dir.path(), "intro.wav", &song));
    let e = r.energy.unwrap();
    let s = &r.structure;
    assert!(s.energy.len() >= 27);
    let entry =
        s.sections.iter().find(|p| (p.time - 32.).abs() < 0.3).unwrap_or_else(|| panic!("{r:?}"));
    assert!(
        entry.energy > e.start + 2.
            && entry.soft_intro
            && entry.pulse
            && entry.phrase
            && entry.confidence >= 0.55,
        "{r:?}"
    );
    assert!(s.phrases.contains(&entry.time));
    assert!(s.sections.windows(2).all(|p| p[1].time > p[0].time));
    assert!(s.energy.iter().all(|e| (1.0..=10.).contains(e)));
}
