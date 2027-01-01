//! Sample-aligned vocal and bass estimates. The loader owns all file I/O.
//! A transition can only subtract stems while the deck is copying the original PCM.
use crate::{frames_to_secs, secs_to_frames};

#[derive(PartialEq)]
pub struct Outro {
    first: u64,
    pcm: Vec<u8>,
}

impl std::fmt::Debug for Outro {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Outro").field("first", &self.first).finish_non_exhaustive()
    }
}

impl Outro {
    /// Little-endian first frame, then 20 s of signed 16-bit V-L, V-R, B-L, B-R.
    pub const BYTES: usize = 8 + 20 * 48000 * 8;
    pub fn from_pcm(pcm: Vec<u8>) -> Option<Self> {
        if pcm.len() != Self::BYTES {
            return None;
        }
        let mut outro = Self::forecast(pcm[..8].try_into().ok()?)?;
        outro.pcm = pcm;
        Some(outro)
    }
    /// The forecast only needs the time range. A deck requires verified PCM.
    pub fn forecast(header: [u8; 8]) -> Option<Self> {
        let first = u64::from_le_bytes(header);
        (first <= 600 * 48000).then_some(Self { first, pcm: Vec::new() })
    }
    fn contains(&self, first: u64, frames: u64) -> bool {
        first >= self.first && first.saturating_add(frames) <= self.first + 20 * 48000
    }
    pub(crate) fn covers(&self, first: u64, frames: u64) -> bool {
        !self.pcm.is_empty() && self.contains(first, frames)
    }
    pub(crate) fn covers_secs(&self, at: f64, secs: f64) -> bool {
        self.contains(secs_to_frames(at), secs_to_frames(secs))
    }
}

/// With less time before the next singer, no fade of the old voice sounds natural.
pub(crate) const MIN_LEAD_SECS: f64 = 1.5;
/// The old voice takes this long to go if there is time.
const VOCAL_FADE_SECS: f64 = 3.0;

pub(crate) struct Handoff {
    first: u64,
    pos: u64,
    length: u64,
    vocal: Option<(u64, u64)>,
    bass: bool,
}

impl Handoff {
    pub fn new(first: u64, length: u64, vocal: Option<f64>, bass: bool) -> Self {
        let vocal = vocal.map(|lead| {
            // Leave room before the next syllable. The voice goes as gently as in a usual
            // crossfade, because it is often in the middle of a line.
            let end = secs_to_frames((lead - 0.06).clamp(0.08, frames_to_secs(length).max(0.08)));
            (end.saturating_sub(secs_to_frames(VOCAL_FADE_SECS)), end)
        });
        Self { first, pos: 0, length, vocal, bass }
    }

    /// Whether the voice and the bass are replaced.
    pub fn parts(&self) -> (bool, bool) {
        (self.vocal.is_some(), self.bass)
    }

    pub fn apply(&mut self, outro: &Outro, audio: &mut [f32]) {
        let smooth = |t: f32| {
            let t = t.clamp(0., 1.);
            t * t * (3. - 2. * t)
        };
        for frame in audio.chunks_exact_mut(2) {
            if self.pos >= self.length {
                break;
            }
            let index = 8 + (self.first + self.pos - outro.first) as usize * 8;
            let sample = |i: usize| {
                i16::from_le_bytes([outro.pcm[index + i], outro.pcm[index + i + 1]]) as f32 / 32767.
            };
            let voice = self.vocal.map_or(0., |(start, end)| {
                smooth(self.pos.saturating_sub(start) as f32 / (end - start) as f32)
            });
            let bass =
                if self.bass { smooth(self.pos as f32 / self.length as f32 * 5. - 2.) } else { 0. };
            for (ch, x) in frame.iter_mut().enumerate() {
                *x -= voice * sample(ch * 2) + bass * sample(4 + ch * 2);
            }
            self.pos += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_moves_first_then_bass_and_neither_reaches_past_the_fade() {
        assert!(Outro::from_pcm(vec![0; 128]).is_none());
        let mut pcm = vec![0; Outro::BYTES];
        pcm[..8].copy_from_slice(&100u64.to_le_bytes());
        for f in pcm[8..].chunks_exact_mut(8) {
            f[..2].copy_from_slice(&16384i16.to_le_bytes());
            f[6..].copy_from_slice(&8192i16.to_le_bytes());
        }
        let outro = Outro::from_pcm(pcm).unwrap();
        assert!(!outro.covers(99, 48000));
        assert!(!outro.covers(101, 960000));
        let mut mix = Handoff::new(100, 48000, Some(0.25), true);
        let mut data = vec![0.75; 96002];
        for part in data.chunks_mut(1920) {
            mix.apply(&outro, part);
        }
        assert_eq!(data[0], 0.75);
        assert!((data[24000] - 0.25).abs() < 0.001);
        assert_eq!(data[24001], 0.75);
        assert!((data[90001] - 0.50).abs() < 0.001);
        assert_eq!(data[96000], 0.75);
    }
}
