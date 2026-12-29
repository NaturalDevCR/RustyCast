//! One pass over a file that yields everything needed to play it well: loudness, cue points, tempo
//! and key, the waveform for display and a fingerprint for finding duplicates.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use ebur128::{EbuR128, Mode};
use rustycast_dsp::{KWeighting, SAMPLE_RATE_HZ, energy_to_lufs};

use crate::fingerprint::FingerprintBuilder;
use crate::rhythm::{Rhythm, RhythmBuilder};
use crate::{DecodeError, Decoder};

pub const WAVEFORM_POINTS: usize = 1000;

/// Resolution of the cue points: 20 ms.
const HOP_FRAMES: usize = 960;
const HOP_SECS: f64 = HOP_FRAMES as f64 / SAMPLE_RATE_HZ as f64;

/// Quieter than this, relative to the track's own loudness, counts as silence.
const SILENCE_LU: f32 = -40.0;
/// Below this the track has begun to end, so the next one may come in.
const MIX_LU: f32 = -8.0;
/// Kept around the audible part, so that soft attacks and reverb tails survive.
const HEAD_SECS: f64 = 0.04;
const TAIL_SECS: f64 = 0.2;
/// Longest part of a slow fade-out that overlaps with the next track.
const MAX_OVERLAP_SECS: f64 = 12.0;
/// Overlap for tracks that end abruptly.
const MIN_OVERLAP_SECS: f64 = 0.3;

#[derive(Clone, Debug, PartialEq)]
pub struct Analysis {
    pub duration: f64,
    /// Integrated loudness. `None` for tracks that are practically silent.
    pub lufs: Option<f32>,
    pub true_peak_db: f32,
    pub cue_in: f64,
    pub cue_out: f64,
    /// Where the next track should start.
    pub mix_at: f64,
    /// Peak values from 0 to 255.
    pub waveform: Vec<u8>,
    pub fingerprint: Vec<u32>,
    pub rhythm: Rhythm,
}

#[derive(Debug, thiserror::Error)]
pub enum AnalysisError {
    #[error(transparent)]
    Decode(#[from] DecodeError),
    #[error("analysis failed: {0}")]
    Loudness(#[from] ebur128::Error),
    #[error("cancelled")]
    Cancelled,
}

/// Decodes a whole file block by block and returns its number of frames. `cancelled` is polled
/// regularly.
pub(crate) fn read_all(
    path: &Path,
    cancelled: impl Fn() -> bool,
    mut each: impl FnMut(&[f32]) -> Result<(), AnalysisError>,
) -> Result<u64, AnalysisError> {
    let mut decoder = Decoder::open(path)?;
    let mut audio = Vec::new();
    loop {
        if cancelled() {
            return Err(AnalysisError::Cancelled);
        }
        audio.clear();
        let more = match decoder.read(&mut audio) {
            Ok(more) => more,
            // Damage near the end still leaves a playable track, exactly as when it goes on air.
            Err(e) if decoder.frames() > SAMPLE_RATE_HZ as u64 * 10 => {
                tracing::debug!(file = %path.display(), "analysis stopped early: {e}");
                false
            }
            Err(e) => return Err(e.into()),
        };
        each(&audio)?;
        if !more {
            return Ok(decoder.frames());
        }
    }
}

/// Analyzes a file. `cancelled` is polled regularly.
pub fn analyze(path: &Path, cancelled: impl Fn() -> bool) -> Result<Analysis, AnalysisError> {
    let mut meter = EbuR128::new(2, SAMPLE_RATE_HZ, Mode::I | Mode::TRUE_PEAK)?;
    let mut weighting = KWeighting::new();
    let mut fingerprint = FingerprintBuilder::new();
    let mut rhythm = RhythmBuilder::new();
    let mut hops: Vec<(f32, f32)> = Vec::new();
    let (mut energy, mut peak, mut frames) = (0.0f64, 0.0f32, 0usize);
    let length = read_all(path, &cancelled, |audio| {
        meter.add_frames_f32(audio)?;
        fingerprint.add(audio);
        rhythm.add(audio);
        for frame in audio.chunks_exact(2) {
            energy += weighting.energy([frame[0], frame[1]]);
            peak = peak.max(frame[0].abs()).max(frame[1].abs());
            frames += 1;
            if frames == HOP_FRAMES {
                hops.push((energy_to_lufs(energy / HOP_FRAMES as f64), peak));
                (energy, peak, frames) = (0.0, 0.0, 0);
            }
        }
        Ok(())
    })?;
    if frames > 0 {
        hops.push((energy_to_lufs(energy / frames as f64), peak));
    }

    let duration = length as f64 / SAMPLE_RATE_HZ as f64;
    let integrated = meter.loudness_global()? as f32;
    let lufs = (integrated.is_finite() && integrated > -65.0).then_some(integrated);
    let true_peak = meter.true_peak(0)?.max(meter.true_peak(1)?) as f32;
    let levels: Vec<f32> = hops.iter().map(|h| h.0).collect();
    let (cue_in, cue_out, mix_at) = cue_points(&levels, lufs, duration);
    Ok(Analysis {
        duration,
        lufs,
        true_peak_db: 20.0 * true_peak.max(1e-6).log10(),
        cue_in,
        cue_out,
        mix_at,
        waveform: waveform(&hops),
        fingerprint: fingerprint.finish(),
        // Practically silent files are not worth the time.
        rhythm: if lufs.is_some() { rhythm.finish(&cancelled)? } else { Rhythm::default() },
    })
}

fn cue_points(levels: &[f32], lufs: Option<f32>, duration: f64) -> (f64, f64, f64) {
    let Some(reference) = lufs else { return (0.0, duration, duration) };
    let audible = |level: &f32| *level > reference + SILENCE_LU;
    let (Some(first), Some(last)) =
        (levels.iter().position(audible), levels.iter().rposition(audible))
    else {
        return (0.0, duration, duration);
    };
    let cue_in = (first as f64 * HOP_SECS - HEAD_SECS).max(0.0);
    let cue_out = ((last + 1) as f64 * HOP_SECS + TAIL_SECS).min(duration);

    // Average over 400 ms, so that the pauses between drum hits do not look like an ending.
    const SPAN: usize = 20;
    let energies: Vec<f64> = levels.iter().map(|l| 10f64.powf(*l as f64 / 10.0)).collect();
    let threshold = 10f64.powf((reference + MIX_LU) as f64 / 10.0);
    let loud_until = (0..=last)
        .rev()
        .find(|&i| {
            let start = (i + 1).saturating_sub(SPAN);
            energies[start..=i].iter().sum::<f64>() / (i + 1 - start) as f64 > threshold
        })
        .map_or(cue_out, |i| (i + 1) as f64 * HOP_SECS);

    let earliest = (cue_out - MAX_OVERLAP_SECS).max(cue_in + (cue_out - cue_in) / 2.0);
    let latest = (cue_out - MIN_OVERLAP_SECS).max(earliest);
    (cue_in, cue_out, loud_until.clamp(earliest, latest))
}

fn waveform(hops: &[(f32, f32)]) -> Vec<u8> {
    let points = WAVEFORM_POINTS.min(hops.len());
    (0..points)
        .map(|i| {
            let range = i * hops.len() / points..((i + 1) * hops.len() / points).max(1);
            let peak = hops[range].iter().fold(0.0f32, |max, h| max.max(h.1));
            (peak.min(1.0) * 255.0).round() as u8
        })
        .collect()
}

/// Identifies exact copies.
pub fn content_hash(path: &Path) -> std::io::Result<[u8; 32]> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0; 256 * 1024];
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(*hasher.finalize().as_bytes()),
            n => hasher.update(&buffer[..n]),
        };
    }
}
