//! Lightweight K-weighted loudness measurement (ITU-R BS.1770) for live control and metering.

use crate::biquad::{Biquad, Coeffs};

const BLOCK_FRAMES: u32 = 4_800;
const BLOCKS: usize = 30;

pub(crate) const SILENCE_LUFS: f32 = -100.0;

/// The K-weighting filter, using the 48 kHz coefficients published in ITU-R BS.1770.
#[derive(Clone, Debug)]
pub struct KWeighting {
    shelf: Biquad,
    high_pass: Biquad,
}

impl Default for KWeighting {
    fn default() -> Self {
        Self::new()
    }
}

impl KWeighting {
    pub fn new() -> Self {
        Self {
            shelf: Biquad::new(Coeffs {
                b0: 1.535_124_859_586_97,
                b1: -2.691_696_189_406_38,
                b2: 1.198_392_810_852_85,
                a1: -1.690_659_293_182_41,
                a2: 0.732_480_774_215_85,
            }),
            high_pass: Biquad::new(Coeffs {
                b0: 1.0,
                b1: -2.0,
                b2: 1.0,
                a1: -1.990_047_454_833_98,
                a2: 0.990_072_250_366_21,
            }),
        }
    }

    /// Returns the summed energy of both channels for one frame.
    #[inline]
    pub fn energy(&mut self, frame: [f32; 2]) -> f64 {
        let shelved = self.shelf.tick(frame);
        let [l, r] = self.high_pass.tick(shelved);
        (l as f64).powi(2) + (r as f64).powi(2)
    }

    pub fn flush_denormals(&mut self) {
        self.shelf.flush_denormals();
        self.high_pass.flush_denormals();
    }
}

/// Loudness of the mean energy reported by [`KWeighting::energy`].
pub fn energy_to_lufs(energy: f64) -> f32 {
    if energy <= 1e-10 { SILENCE_LUFS } else { (-0.691 + 10.0 * energy.log10()) as f32 }
}

/// Momentary (400 ms) and short-term (3 s) loudness of a stereo stream.
#[derive(Clone, Debug)]
pub struct LoudnessMeter {
    weighting: KWeighting,
    blocks: [f64; BLOCKS],
    next: usize,
    filled: usize,
    sum: f64,
    frames: u32,
}

impl Default for LoudnessMeter {
    fn default() -> Self {
        Self::new()
    }
}

impl LoudnessMeter {
    pub fn new() -> Self {
        Self {
            weighting: KWeighting::new(),
            blocks: [0.0; BLOCKS],
            next: 0,
            filled: 0,
            sum: 0.0,
            frames: 0,
        }
    }

    pub fn add(&mut self, audio: &[f32]) {
        for frame in audio.chunks_exact(2) {
            self.sum += self.weighting.energy([frame[0], frame[1]]);
            self.frames += 1;
            if self.frames == BLOCK_FRAMES {
                self.blocks[self.next] = self.sum / BLOCK_FRAMES as f64;
                self.next = (self.next + 1) % BLOCKS;
                self.filled = (self.filled + 1).min(BLOCKS);
                self.sum = 0.0;
                self.frames = 0;
            }
        }
        self.weighting.flush_denormals();
    }

    fn mean_of_last(&self, count: usize) -> f64 {
        let count = count.min(self.filled);
        if count == 0 {
            return 0.0;
        }
        let total: f64 = (1..=count).map(|i| self.blocks[(self.next + BLOCKS - i) % BLOCKS]).sum();
        total / count as f64
    }

    pub fn momentary(&self) -> f32 {
        energy_to_lufs(self.mean_of_last(4))
    }

    pub fn short_term(&self) -> f32 {
        energy_to_lufs(self.mean_of_last(BLOCKS))
    }
}
