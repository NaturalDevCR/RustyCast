use crate::biquad::{Biquad, Coeffs, Q_BUTTERWORTH};
use crate::settings::{EQ_BANDS, EqBand, EqKind, EqSettings, HighPassSettings};
use crate::{RAMP_SAMPLES, Ramp, SAMPLE_RATE, gain_to_db};

/// 24 dB/octave Butterworth high-pass.
#[derive(Clone, Debug)]
pub(crate) struct HighPass {
    filters: [Biquad; 2],
    wet: Ramp,
}

impl HighPass {
    fn coeffs(s: &HighPassSettings) -> [Coeffs; 2] {
        // Pole quality factors of a 4th order Butterworth filter.
        [0.541_196_1, 1.306_563].map(|q| Coeffs::high_pass(s.freq as f64, q))
    }

    pub fn new(s: &HighPassSettings) -> Self {
        Self {
            filters: Self::coeffs(s).map(Biquad::new),
            wet: Ramp::new(if s.enabled { 1.0 } else { 0.0 }),
        }
    }

    pub fn set(&mut self, s: &HighPassSettings) {
        for (filter, coeffs) in self.filters.iter_mut().zip(Self::coeffs(s)) {
            filter.set(coeffs);
        }
        self.wet.set(if s.enabled { 1.0 } else { 0.0 });
    }

    pub fn process(&mut self, audio: &mut [f32]) {
        if self.wet.is_settled_at(0.0) {
            self.filters.iter_mut().for_each(Biquad::reset);
            return;
        }
        for frame in audio.chunks_exact_mut(2) {
            let dry = [frame[0], frame[1]];
            let [a, b] = &mut self.filters;
            let filtered = b.tick(a.tick(dry));
            let wet = self.wet.next();
            for ch in 0..2 {
                frame[ch] = dry[ch] + wet * (filtered[ch] - dry[ch]);
            }
        }
        self.filters.iter_mut().for_each(Biquad::flush_denormals);
    }
}

/// How often a moving band gets new coefficients.
const CONTROL_FRAMES: usize = 16;
/// How long the detector remembers a peak. Bridges the gaps between the crests of low notes.
const DETECTOR_MS: f32 = 30.0;
/// Per control interval. Knobs of a moving band settle in roughly 20 ms.
const PARAMETER_SMOOTHING: f64 = 0.06;
/// How much of the level above the threshold a moving band takes away, before its range ends.
const SLOPE: f32 = 0.75;

fn coeffs(kind: EqKind, freq: f64, q: f64, gain: f64) -> Coeffs {
    match kind {
        // A shelf with a high Q rings; Butterworth is the steepest one without a bump.
        EqKind::LowShelf => Coeffs::low_shelf(freq, q.min(Q_BUTTERWORTH), gain),
        EqKind::HighShelf => Coeffs::high_shelf(freq, q.min(Q_BUTTERWORTH), gain),
        EqKind::Bell | EqKind::Notch => Coeffs::bell(freq, q, gain),
    }
}

fn band_coeffs(on: bool, b: &EqBand) -> Coeffs {
    let (freq, q) = (b.freq as f64, b.q as f64);
    if on && b.kind == EqKind::Notch {
        return Coeffs::notch(freq, q);
    }
    coeffs(b.kind, freq, q, if on { b.gain_db as f64 } else { 0.0 })
}

/// Selects what the band itself changes.
fn detector_coeffs(b: &EqBand) -> Coeffs {
    let freq = b.freq as f64;
    match b.kind {
        EqKind::LowShelf => Coeffs::low_pass(freq, Q_BUTTERWORTH),
        EqKind::HighShelf => Coeffs::high_pass(freq, Q_BUTTERWORTH),
        EqKind::Bell | EqKind::Notch => Coeffs::band_pass(freq, b.q as f64),
    }
}

fn is_moving(on: bool, b: &EqBand) -> bool {
    on && b.dynamic.enabled && b.kind != EqKind::Notch
}

#[derive(Clone, Debug)]
struct Band {
    settings: EqBand,
    filter: Biquad,
    detector: Biquad,
    moving: bool,
    attack: f32,
    release: f32,
    peak: f32,
    /// What the dynamics add to the gain at the moment.
    change_db: f32,
    /// Follow the settings smoothly while the band moves.
    freq: f64,
    q: f64,
    gain_db: f64,
    control: usize,
}

impl Band {
    fn new(on: bool, b: &EqBand) -> Self {
        let mut band = Self {
            settings: *b,
            filter: Biquad::new(band_coeffs(on, b)),
            detector: Biquad::new(detector_coeffs(b)),
            moving: is_moving(on, b),
            attack: 0.0,
            release: 0.0,
            peak: 0.0,
            change_db: 0.0,
            freq: b.freq as f64,
            q: b.q as f64,
            gain_db: b.gain_db as f64,
            control: 0,
        };
        band.times();
        band
    }

    fn times(&mut self) {
        let k = |ms: f32| 1.0 - (-(CONTROL_FRAMES as f32) / (ms * 0.001 * SAMPLE_RATE)).exp();
        self.attack = k(self.settings.dynamic.attack_ms);
        self.release = k(self.settings.dynamic.release_ms);
    }

    fn set(&mut self, on: bool, b: &EqBand) {
        let was_moving = std::mem::replace(&mut self.moving, is_moving(on, b));
        // Between two shapes there is no way through the parameters, only through the coefficients.
        let reshaped = self.settings.kind != b.kind;
        self.settings = *b;
        self.times();
        self.detector.set(detector_coeffs(b));
        if !self.moving {
            self.filter.set(band_coeffs(on, b));
            self.change_db = 0.0;
            self.peak = 0.0;
        }
        if !self.moving || !was_moving || reshaped {
            (self.freq, self.q, self.gain_db) = (b.freq as f64, b.q as f64, b.gain_db as f64);
        }
        if self.moving && (!was_moving || reshaped) {
            let gain = self.gain_db + self.change_db as f64;
            self.filter.glide(coeffs(b.kind, self.freq, self.q, gain), RAMP_SAMPLES);
        }
    }

    fn update(&mut self) {
        let level = gain_to_db(self.peak);
        self.peak *= (-(CONTROL_FRAMES as f32) / (DETECTOR_MS * 0.001 * SAMPLE_RATE)).exp();
        // A longer way, such as to another shape, is finished first. Nothing may add up meanwhile,
        // because it would be heard as a jump at the end.
        if self.filter.is_gliding() {
            return;
        }
        let b = &self.settings;
        let range = b.dynamic.range_db;
        let over = (level - b.dynamic.threshold_db).max(0.0);
        // Rises softly from the threshold on and approaches the range.
        let wanted =
            if range == 0.0 { 0.0 } else { range * (1.0 - (-SLOPE * over / range.abs()).exp()) };
        let k = if wanted.abs() > self.change_db.abs() { self.attack } else { self.release };
        self.change_db += k * (wanted - self.change_db);

        self.freq *= (b.freq as f64 / self.freq).powf(PARAMETER_SMOOTHING);
        self.q += PARAMETER_SMOOTHING * (b.q as f64 - self.q);
        self.gain_db += PARAMETER_SMOOTHING * (b.gain_db as f64 - self.gain_db);
        let gain = self.gain_db + self.change_db as f64;
        self.filter.glide(coeffs(b.kind, self.freq, self.q, gain), CONTROL_FRAMES as u32);
    }

    /// `input` is the signal before the equalizer, so that bands do not influence each other.
    fn process(&mut self, audio: &mut [f32], input: &[f32]) {
        if !self.moving {
            self.filter.process(audio);
            return;
        }
        for (frame, input) in audio.chunks_exact_mut(2).zip(input.chunks_exact(2)) {
            let heard = self.detector.tick([input[0], input[1]]);
            self.peak = self.peak.max(heard[0].abs()).max(heard[1].abs());
            if self.control == 0 {
                self.update();
            }
            self.control = (self.control + 1) % CONTROL_FRAMES;
            frame.copy_from_slice(&self.filter.tick([frame[0], frame[1]]));
        }
        self.filter.flush_denormals();
        self.detector.flush_denormals();
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Eq([Band; EQ_BANDS]);

impl Eq {
    pub fn new(s: &EqSettings) -> Self {
        Self(std::array::from_fn(|i| Band::new(s.enabled && s.bands[i].enabled, &s.bands[i])))
    }

    pub fn set(&mut self, s: &EqSettings) {
        for (band, settings) in self.0.iter_mut().zip(&s.bands) {
            band.set(s.enabled && settings.enabled, settings);
        }
    }

    /// What the dynamics of every band add to its gain at the moment.
    pub fn change_db(&self) -> [f32; EQ_BANDS] {
        std::array::from_fn(|i| self.0[i].change_db)
    }

    pub fn level_db(&self) -> [f32; EQ_BANDS] {
        std::array::from_fn(|i| gain_to_db(self.0[i].peak).max(-100.0))
    }

    /// `input` is a copy of `audio`.
    pub fn process(&mut self, audio: &mut [f32], input: &[f32]) {
        self.0.iter_mut().for_each(|b| b.process(audio, input));
    }
}
