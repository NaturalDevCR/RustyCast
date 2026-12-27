//! How loud a long recording is over time, to find the songs in it.

use std::path::Path;

use ebur128::{EbuR128, Mode};
use rustycast_dsp::{KWeighting, SAMPLE_RATE_HZ, energy_to_lufs};

use crate::AnalysisError;
use crate::analyze::read_all;

/// 100 ms.
const STEP_FRAMES: usize = SAMPLE_RATE_HZ as usize / 10;

#[derive(Clone, Debug, PartialEq)]
pub struct Levels {
    /// In seconds.
    pub duration: f64,
    /// Integrated loudness in LUFS. `None` for what is practically silent.
    pub lufs: Option<f32>,
    /// Loudness of every 100 ms, in LUFS.
    pub steps: Vec<f32>,
}

/// Measures a file. `cancelled` is polled regularly, and `progress` hears how many seconds are done.
pub fn measure(
    path: &Path,
    cancelled: impl Fn() -> bool,
    mut progress: impl FnMut(f64),
) -> Result<Levels, AnalysisError> {
    let mut meter = EbuR128::new(2, SAMPLE_RATE_HZ, Mode::I)?;
    let mut weighting = KWeighting::new();
    let mut steps = Vec::new();
    let (mut energy, mut frames) = (0.0f64, 0usize);
    let length = read_all(path, cancelled, |audio| {
        meter.add_frames_f32(audio)?;
        for frame in audio.chunks_exact(2) {
            energy += weighting.energy([frame[0], frame[1]]);
            frames += 1;
            if frames == STEP_FRAMES {
                steps.push(energy_to_lufs(energy / STEP_FRAMES as f64));
                (energy, frames) = (0.0, 0);
            }
        }
        weighting.flush_denormals();
        progress(steps.len() as f64 / 10.0);
        Ok(())
    })?;
    if frames > 0 {
        steps.push(energy_to_lufs(energy / frames as f64));
    }
    let lufs = meter.loudness_global()? as f32;
    Ok(Levels {
        duration: length as f64 / f64::from(SAMPLE_RATE_HZ),
        lufs: (lufs.is_finite() && lufs > -65.0).then_some(lufs),
        steps,
    })
}
