//! Spectrum analyzer for the display. Only runs while somebody looks at it.

use std::f32::consts::TAU;
use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use serde::Serialize;

use crate::SAMPLE_RATE;

/// About 170 ms. Shorter windows cannot tell low notes apart.
const SIZE: usize = 8192;
/// Points of the display, evenly spaced on a logarithmic scale from 20 Hz to 20 kHz.
pub const SPECTRUM_BANDS: usize = 121;
const LOWEST: f32 = 20.0;
const HIGHEST: f32 = 20_000.0;
/// Every point covers a sixth of an octave.
const WIDTH_OCTAVES: f32 = 1.0 / 6.0;
/// The window spreads a pure tone over this many bins.
const MIN_BINS: f32 = 3.0;
const FLOOR_DB: f32 = -100.0;

/// Levels in dB. A sine wave at full scale reaches 0.
#[derive(Clone, Debug, Default, PartialEq, Serialize, utoipa::ToSchema)]
pub struct Spectrum {
    /// Before the equalizer.
    pub input: Vec<f32>,
    /// What listeners hear.
    pub output: Vec<f32>,
}

/// The last samples of a stereo signal. Left and right are the two parts of a complex number.
#[derive(Clone)]
struct Tap {
    ring: Vec<Complex32>,
    at: usize,
}

impl Tap {
    fn new() -> Self {
        Self { ring: vec![Complex32::ZERO; SIZE], at: 0 }
    }

    fn add(&mut self, audio: &[f32]) {
        for frame in audio.chunks_exact(2) {
            self.ring[self.at] = Complex32::new(frame[0], frame[1]);
            self.at = (self.at + 1) % SIZE;
        }
    }
}

#[derive(Clone)]
pub(crate) struct Analyzer {
    input: Tap,
    output: Tap,
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    /// Turns the power of a bin into the power of the tone that caused it.
    scale: f32,
    work: Vec<Complex32>,
    scratch: Vec<Complex32>,
}

impl Default for Analyzer {
    fn default() -> Self {
        let fft = FftPlanner::new().plan_fft_forward(SIZE);
        let window: Vec<f32> =
            (0..SIZE).map(|i| 0.5 - 0.5 * (TAU * i as f32 / SIZE as f32).cos()).collect();
        let energy: f32 = window.iter().map(|w| w * w).sum();
        Self {
            input: Tap::new(),
            output: Tap::new(),
            scratch: vec![Complex32::ZERO; fft.get_inplace_scratch_len()],
            work: vec![Complex32::ZERO; SIZE],
            fft,
            window,
            // Both channels and both halves of the spectrum are added up.
            scale: 1.0 / (SIZE as f32 * energy),
        }
    }
}

impl Analyzer {
    pub fn add(&mut self, input: &[f32], output: &[f32]) {
        self.input.add(input);
        self.output.add(output);
    }

    pub fn spectrum(&mut self) -> Spectrum {
        let Self { input, output, fft, window, scale, work, scratch } = self;
        let mut levels = |tap: &Tap| {
            for (i, (x, w)) in work.iter_mut().zip(window.iter()).enumerate() {
                *x = tap.ring[(tap.at + i) % SIZE] * *w;
            }
            fft.process_with_scratch(work, scratch);
            // With left and right in one complex signal, k and -k together hold the power of both.
            let power = |k: usize| (work[k].norm_sqr() + work[SIZE - k].norm_sqr()) * *scale;
            (0..SPECTRUM_BANDS).map(|i| level(i, power)).collect()
        };
        Spectrum { input: levels(input), output: levels(output) }
    }
}

fn level(point: usize, power: impl Fn(usize) -> f32) -> f32 {
    let at = point as f32 / (SPECTRUM_BANDS - 1) as f32;
    let center = LOWEST * (HIGHEST / LOWEST).powf(at) / SAMPLE_RATE * SIZE as f32;
    let half = (center * (2f32.powf(WIDTH_OCTAVES / 2.0) - 2f32.powf(-WIDTH_OCTAVES / 2.0)) / 2.0)
        .max(MIN_BINS / 2.0);
    // Bin `k` reaches from k - ½ to k + ½.
    let (from, to) = ((center - half + 0.5).max(1.0), center + half + 0.5);
    let sum: f32 = (from as usize..=(to as usize).min(SIZE / 2 - 1))
        .map(|k| power(k) * (to.min(k as f32 + 1.0) - from.max(k as f32)).max(0.0))
        .sum();
    let db = (10.0 * sum.max(1e-12).log10()).max(FLOOR_DB);
    (db * 10.0).round() / 10.0
}
