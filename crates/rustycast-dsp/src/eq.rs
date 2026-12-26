use crate::Ramp;
use crate::biquad::{Biquad, Coeffs, Q_BUTTERWORTH};
use crate::settings::{EQ_BANDS, EqBand, EqKind, EqSettings, HighPassSettings};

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

#[derive(Clone, Debug)]
pub(crate) struct Eq([Biquad; EQ_BANDS]);

fn band_coeffs(enabled: bool, b: &EqBand) -> Coeffs {
    let on = enabled && b.enabled;
    let (freq, q) = (b.freq as f64, b.q as f64);
    let gain = if on { b.gain_db as f64 } else { 0.0 };
    match b.kind {
        // A shelf with a high Q rings; Butterworth is the steepest one without a bump.
        EqKind::LowShelf => Coeffs::low_shelf(freq, q.min(Q_BUTTERWORTH), gain),
        EqKind::HighShelf => Coeffs::high_shelf(freq, q.min(Q_BUTTERWORTH), gain),
        EqKind::Notch if on => Coeffs::notch(freq, q),
        EqKind::Bell | EqKind::Notch => Coeffs::bell(freq, q, gain),
    }
}

impl Eq {
    pub fn new(s: &EqSettings) -> Self {
        Self(std::array::from_fn(|i| Biquad::new(band_coeffs(s.enabled, &s.bands[i]))))
    }

    pub fn set(&mut self, s: &EqSettings) {
        for (filter, band) in self.0.iter_mut().zip(&s.bands) {
            filter.set(band_coeffs(s.enabled, band));
        }
    }

    pub fn process(&mut self, audio: &mut [f32]) {
        self.0.iter_mut().for_each(|f| f.process(audio));
    }
}
