use serde::Serialize;

use crate::agc::Agc;
use crate::eq::{Eq, HighPass};
use crate::limiter::Limiter;
use crate::loudness::LoudnessMeter;
use crate::multiband::Multiband;
use crate::settings::{COMP_BANDS, DspSettings};
use crate::stereo::Stereo;
use crate::{Ramp, gain_to_db};

/// Internal work size: small enough for the stack, and a multiple of every control interval so that
/// results do not depend on how the caller slices the audio.
const CHUNK: usize = 240 * 2;
/// 24 dB over full scale. Real audio stays far below; a corrupt sample must not blind the AGC.
const INPUT_LIMIT: f32 = 16.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, utoipa::ToSchema)]
pub struct Meters {
    pub input_peak_db: f32,
    pub output_peak_db: f32,
    pub momentary_lufs: f32,
    pub short_term_lufs: f32,
    pub agc_gain_db: f32,
    pub band_reduction_db: [f32; COMP_BANDS],
    pub limiter_reduction_db: f32,
}

/// The complete processing chain of one station.
pub struct Chain {
    settings: DspSettings,
    high_pass: HighPass,
    agc: Agc,
    eq: Eq,
    multiband: Multiband,
    stereo: Stereo,
    limiter: Limiter,
    wet: Ramp,
    loudness: LoudnessMeter,
    input_peak: f32,
    output_peak: f32,
}

fn peak(audio: &[f32]) -> f32 {
    audio.iter().fold(0.0, |max, x| max.max(x.abs()))
}

impl Chain {
    pub fn new(settings: DspSettings) -> Self {
        Self {
            high_pass: HighPass::new(&settings.high_pass),
            agc: Agc::new(&settings.agc),
            eq: Eq::new(&settings.eq),
            multiband: Multiband::new(&settings.multiband),
            stereo: Stereo::new(&settings.stereo),
            limiter: Limiter::new(&settings.limiter),
            wet: Ramp::new(if settings.bypass { 0.0 } else { 1.0 }),
            loudness: LoudnessMeter::new(),
            input_peak: 0.0,
            output_peak: 0.0,
            settings,
        }
    }

    pub fn settings(&self) -> &DspSettings {
        &self.settings
    }

    /// Moves to new settings without interrupting the audio.
    ///
    /// Settings must have passed [`DspSettings::validate`].
    pub fn apply(&mut self, settings: DspSettings) {
        self.high_pass.set(&settings.high_pass);
        self.agc.set(&settings.agc);
        self.eq.set(&settings.eq);
        self.multiband.set(&settings.multiband);
        self.stereo.set(&settings.stereo);
        self.limiter.set(&settings.limiter);
        self.wet.set(if settings.bypass { 0.0 } else { 1.0 });
        self.settings = settings;
    }

    pub fn process(&mut self, interleaved: &mut [f32]) {
        debug_assert!(interleaved.len().is_multiple_of(2));
        for chunk in interleaved.chunks_mut(CHUNK) {
            self.process_chunk(chunk);
        }
    }

    fn process_chunk(&mut self, audio: &mut [f32]) {
        for x in audio.iter_mut() {
            *x = if x.is_finite() { x.clamp(-INPUT_LIMIT, INPUT_LIMIT) } else { 0.0 };
        }
        self.input_peak = self.input_peak.max(peak(audio));

        let mut dry = [0.0f32; CHUNK];
        let dry = &mut dry[..audio.len()];
        dry.copy_from_slice(audio);

        self.high_pass.process(audio);
        self.agc.process(audio);
        self.eq.process(audio);
        self.multiband.process(audio);
        self.stereo.process(audio);

        if !self.wet.is_settled_at(1.0) {
            for (frame, dry) in audio.chunks_exact_mut(2).zip(dry.chunks_exact(2)) {
                let wet = self.wet.next();
                for ch in 0..2 {
                    frame[ch] = dry[ch] + wet * (frame[ch] - dry[ch]);
                }
            }
        }

        self.limiter.process(audio);
        self.output_peak = self.output_peak.max(peak(audio));
        self.loudness.add(audio);
    }

    /// Current readings. Peaks and limiter reduction cover the time since the previous call.
    pub fn take_meters(&mut self) -> Meters {
        Meters {
            input_peak_db: gain_to_db(std::mem::take(&mut self.input_peak)),
            output_peak_db: gain_to_db(std::mem::take(&mut self.output_peak)),
            momentary_lufs: self.loudness.momentary(),
            short_term_lufs: self.loudness.short_term(),
            agc_gain_db: if self.settings.bypass { 0.0 } else { self.agc.gain_db() },
            band_reduction_db: self.multiband.reduction_db(),
            limiter_reduction_db: self.limiter.take_reduction_db(),
        }
    }
}
