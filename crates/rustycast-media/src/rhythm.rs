//! Tempo, key, beats and energy of a song. The engine comes from The J, by the same author.

mod energy;
mod grid;
mod harmony;
mod sections;
mod tempo;
mod voice;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use rustycast_dsp::SAMPLE_RATE_HZ;

pub use self::energy::Energy;
pub use self::grid::{Anchor, Beat, Grid};
use self::harmony::Harmony;
use self::tempo::Onsets;
use crate::analyze::read_all;
use crate::resample::Resampler;
use crate::{AnalysisError, MusicalKey};

/// Increases when the results change enough to go through the library again.
pub const RHYTHM_VERSION: i64 = 4;

/// Below these confidences a value is likely to be wrong.
pub const DOUBTFUL_BPM: f32 = 0.17;
pub const DOUBTFUL_KEY: f32 = 0.04;

/// The engine works on mono audio at this rate.
const RATE: usize = 12_000;
/// Jingles have no tempo worth knowing.
const MIN_SAMPLES: usize = 30 * RATE;
/// Longer recordings have more than one tempo.
const MAX_SAMPLES: usize = 600 * RATE;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rhythm {
    /// Rounded to two decimals.
    pub bpm: Option<f64>,
    /// How clearly the beat repeats, from 0 to 1.
    pub bpm_confidence: f32,
    pub key: Option<MusicalKey>,
    /// Distance to the next best key. Close to 0 it is a guess.
    pub key_confidence: f32,
    /// Where the beats are, in seconds from the start of the file. Empty without a tempo.
    pub grid: Grid,
    /// How clearly the first beat of a bar stands out. At 0 it is a guess.
    pub bar_confidence: f32,
    pub energy: Option<Energy>,
    pub structure: rustycast_cues::Structure,
}

/// Collects a song as mono audio, because the engine wants all of it at once.
pub(crate) struct RhythmBuilder {
    resampler: Option<Resampler>,
    speech_rate: Option<Resampler>,
    speech: Vec<f32>,
    stereo: Vec<f32>,
    mono: Vec<f32>,
    given_up: bool,
}

impl RhythmBuilder {
    pub fn new() -> Self {
        Self {
            resampler: Resampler::new(SAMPLE_RATE_HZ, RATE as u32)
                .expect("both rates are supported"),
            speech_rate: Resampler::new(SAMPLE_RATE_HZ, 16_000).expect("supported rates"),
            speech: Vec::new(),
            stereo: Vec::new(),
            // Always the same size. macOS keeps freed blocks of every other size.
            mono: Vec::with_capacity(MAX_SAMPLES),
            given_up: false,
        }
    }

    pub fn add(&mut self, audio: &[f32]) {
        self.convert(|resampler, out| resampler.push(audio, out));
    }

    fn convert(&mut self, run: impl Fn(&mut Resampler, &mut Vec<f32>) -> Result<(), String>) {
        let Some(resampler) = self.resampler.as_mut().filter(|_| !self.given_up) else { return };
        self.stereo.clear();
        if let Err(e) = run(resampler, &mut self.stereo) {
            tracing::warn!("tempo and key: {e}");
            self.given_up = true;
        }
        // Checked before extending, so that the buffer never grows.
        self.given_up |= self.mono.len() + self.stereo.len() / 2 > MAX_SAMPLES;
        if self.given_up {
            self.mono = Vec::new();
            self.speech = Vec::new();
        } else {
            self.mono.extend(self.stereo.chunks_exact(2).map(|f| (f[0] + f[1]) / 2.0));
            self.stereo.clear();
            if let Some(rate) = self.speech_rate.as_mut() {
                if run(rate, &mut self.stereo).is_ok() {
                    self.speech.extend(self.stereo.chunks_exact(2).map(|f| (f[0] + f[1]) * 0.5));
                } else {
                    self.speech_rate = None;
                    self.speech.clear();
                }
            }
        }
    }

    /// Without a result there are simply no values. That never makes a file unplayable.
    pub fn finish(mut self, cancelled: &impl Fn() -> bool) -> Result<Rhythm, AnalysisError> {
        self.convert(|resampler, out| resampler.finish(out));
        if self.given_up || self.mono.len() < MIN_SAMPLES {
            return Ok(Rhythm::default());
        }
        let result = catch_unwind(AssertUnwindSafe(|| detect(&self.mono, &self.speech, cancelled)))
            .unwrap_or_else(|_| {
                tracing::warn!("tempo and key: the detector crashed");
                Rhythm::default()
            });
        if cancelled() { Err(AnalysisError::Cancelled) } else { Ok(result) }
    }
}

fn detect(pcm: &[f32], speech: &[f32], cancelled: &impl Fn() -> bool) -> Rhythm {
    let peak = pcm.iter().fold(0.0f32, |peak, x| peak.max(x.abs()));
    if peak < 0.0001 || !pcm.iter().all(|x| x.is_finite()) {
        return Rhythm::default();
    }
    let loud = |x: &f32| x.abs() > peak * 0.02;
    let seconds = |sample: Option<usize>| sample.unwrap_or_default() as f32 / RATE as f32;
    let (start, end) = (seconds(pcm.iter().position(loud)), seconds(pcm.iter().rposition(loud)));
    let harmony = Harmony::new(pcm);
    let onsets = Onsets::new(pcm);
    let pulse = tempo::track(pcm, &onsets, &harmony, start, end);
    let (key, key_confidence) = harmony.key();
    // Without a pulse the engine answers 120 with no strength at all.
    let bpm = (pulse.strength > 0.0 && (20.0..=300.0).contains(&pulse.bpm))
        .then(|| (pulse.bpm as f64 * 100.0).round() / 100.0);
    Rhythm {
        structure: sections::analyze(speech, &pulse, &onsets.sound, &harmony, end, cancelled),
        bpm,
        bpm_confidence: pulse.strength,
        key,
        key_confidence,
        grid: if bpm.is_some() { pulse.grid } else { Grid::default() },
        bar_confidence: if bpm.is_some() { pulse.accent } else { 0.0 },
        energy: Energy::new(&onsets.sound),
    }
}

/// Refresh musical analysis for tracks that already have loudness and cue points.
pub fn detect_rhythm(path: &Path, cancelled: impl Fn() -> bool) -> Result<Rhythm, AnalysisError> {
    let mut rhythm = RhythmBuilder::new();
    read_all(path, &cancelled, |audio| {
        rhythm.add(audio);
        Ok(())
    })?;
    rhythm.finish(&cancelled)
}
