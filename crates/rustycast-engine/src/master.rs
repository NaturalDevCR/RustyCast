//! Everything between the mixer and the encoders. The station on air and the previews share it, so
//! that there is one place that decides how the sound is processed.

use rustycast_dsp::{Chain, DspSettings, SAMPLE_RATE};

use crate::{BLOCK_FRAMES, BLOCK_SAMPLES};

/// The settings, and the seconds to get there if that has not happened yet.
pub(crate) type Wanted = (DspSettings, Option<f32>);

/// Moves from one sound to another. Both chains work until the old one is no longer heard.
#[derive(Clone)]
struct SoundFade {
    old: Box<Chain>,
    block: Vec<f32>,
    /// Share of the new sound, from 0 to 1.
    share: f32,
    step: f32,
}

impl SoundFade {
    /// `chain` gets the new settings. The copy keeps its state, so both continue without a gap.
    fn start(chain: &mut Chain, settings: DspSettings, secs: f32) -> Self {
        let old = Box::new(chain.copy_state());
        chain.apply(settings);
        let step = 1.0 / (secs * SAMPLE_RATE);
        Self { old, block: vec![0.0; BLOCK_SAMPLES], share: 0.0, step }
    }

    fn process(&mut self, chain: &mut Chain, block: &mut [f32]) {
        self.block.copy_from_slice(block);
        self.old.process(&mut self.block);
        chain.process(block);
        for (new, old) in block.chunks_exact_mut(2).zip(self.block.chunks_exact(2)) {
            self.share = (self.share + self.step).min(1.0);
            for ch in 0..2 {
                new[ch] = old[ch] + self.share * (new[ch] - old[ch]);
            }
        }
    }
}

#[derive(Clone)]
pub(crate) struct Master {
    pub chain: Chain,
    fade: Option<SoundFade>,
    volume: f32,
}

impl Master {
    pub fn new(settings: DspSettings, volume: f32) -> Self {
        Self { chain: Chain::new(settings), fade: None, volume }
    }

    /// Everything the processors remember, to go on elsewhere. Leaves out the spectrum.
    pub fn copy_state(&mut self) -> Self {
        Self { chain: self.chain.copy_state(), fade: self.fade.clone(), volume: self.volume }
    }

    /// Call this before mixing a block: the mixer needs the settings for the gain of the tracks.
    pub fn adopt(&mut self, wanted: &mut Wanted) {
        match wanted.1 {
            Some(secs) if secs > 0.0 => {
                // One after the other: a second one has to wait.
                if self.fade.is_none() {
                    wanted.1 = None;
                    if wanted.0 != *self.chain.settings() {
                        self.fade = Some(SoundFade::start(&mut self.chain, wanted.0, secs));
                    }
                }
            }
            Some(_) => {
                wanted.1 = None;
                self.chain.apply(wanted.0);
            }
            None => {}
        }
    }

    /// Turns a block of the mixer into what the encoders get.
    pub fn process(&mut self, block: &mut [f32], volume: f32) {
        match &mut self.fade {
            Some(fade) => {
                fade.process(&mut self.chain, block);
                self.fade.take_if(|f| f.share >= 1.0);
            }
            None => self.chain.process(block),
        }
        if self.volume != 1.0 || volume != 1.0 {
            let step = (volume - self.volume) / BLOCK_FRAMES as f32;
            for frame in block.chunks_exact_mut(2) {
                self.volume += step;
                frame[0] *= self.volume;
                frame[1] *= self.volume;
            }
            self.volume = volume;
        }
    }
}
