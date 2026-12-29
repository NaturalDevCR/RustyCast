//! How energetic a song is, as DJs rate it: from 1, very calm, to 10.

use super::tempo::{FPS, Sound};

/// The part at each end that another song is mixed with, and what is heard around it.
const EDGE: usize = (20. * FPS) as usize;
/// Mean over one second, so that the pauses between drum hits do not count as quiet.
const SECOND: usize = FPS as usize;
/// Below these shares of the level of the song it has not begun yet, or is ending already.
const BEGUN: f32 = 0.003;
const ENDING: f32 = 0.16;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Energy {
    pub whole: f32,
    /// The first 20 seconds.
    pub start: f32,
    /// The last 20 seconds before it dies away.
    pub end: f32,
}

/// What is measured of a passage: attacks, treble, and how far peaks stand out in decibels. All of
/// it is compared with the level of the whole recording.
fn measure(sound: &[Sound]) -> [f32; 3] {
    let mean = |f: fn(&Sound) -> f32| sound.iter().map(f).sum::<f32>() / sound.len() as f32;
    // The highest sample of every tenth of a second, without the few that are higher still.
    let mut peaks: Vec<f32> =
        sound.chunks(10).map(|s| s.iter().fold(0f32, |p, s| p.max(s.peak))).collect();
    peaks.sort_by(f32::total_cmp);
    let peak = peaks[(peaks.len() - 1) * 95 / 100];
    [
        (mean(|s| s.attack) + 0.1).ln(),
        mean(|s| s.treble),
        20. * (peak.max(1e-4) / mean(|s| s.power).sqrt().max(1e-4)).log10(),
    ]
}

/// Fitted to the energy that Echo Nest gave 130 songs of the Free Music Archive.
const BASE: f32 = 3.912;
const WEIGHTS: [f32; 3] = [3.336, 2.372, -0.332];

// Keep the calibrated attack/treble/crest estimate. Count low-frequency *pulses*
// instead of a constant bass note. Weight the sustained level relative to this
// recording, so turning the file up or down cannot manufacture energy.
pub(super) fn rate(sound: &[Sound]) -> f32 {
    if sound.is_empty() {
        return 1.0;
    }
    let mean = sound.iter().map(|s| s.power).sum::<f32>() / sound.len() as f32;
    let kicks = sound
        .chunks(20)
        .filter(|w| {
            let (min, max) =
                w.iter().fold((f32::MAX, 0f32), |(lo, hi), s| (lo.min(s.bass), hi.max(s.bass)));
            max > 0.12 && max > 4. * min
        })
        .count();
    let drive = kicks as f32 / sound.len().div_ceil(20) as f32;
    let level = (mean.max(0.001).log10() * 1.2).clamp(-3., 0.3);
    let sum: f32 = measure(sound).iter().zip(WEIGHTS).map(|(x, w)| x * w).sum();
    ((BASE + sum + level + drive * 0.9).clamp(1., 10.) * 10.).round() / 10.
}

/// Local drive, low-end activity, vocal occupancy, spectral occupancy,
/// relative level and direction of the level over this window.
pub(super) fn profile(sound: &[Sound], voice: f32) -> rustycast_cues::Profile {
    let mean =
        |s: &[Sound], f: fn(&Sound) -> f32| s.iter().map(f).sum::<f32>() / s.len().max(1) as f32;
    let intensity =
        |s: &[Sound]| ((mean(s, |v| v.power).max(0.0001).log10() + 2.5) / 3.).clamp(0., 1.);
    let (left, right) = sound.split_at(sound.len() / 2);
    let mut hits = 0;
    let mut bass = 0;
    let mut last = None;
    for (i, pair) in sound.windows(2).enumerate() {
        if pair[1].attack > 0.7
            && pair[1].attack > pair[0].attack * 1.3
            && last.is_none_or(|j| i - j > 7)
        {
            last = Some(i);
            hits += 1;
        }
        if pair[1].bass > 0.08 && pair[1].bass > pair[0].bass * 1.35 {
            bass += 1;
        }
    }
    let seconds = (sound.len() as f32 / FPS).max(0.5);
    let unit = |n: f32| (n * 100.).round().clamp(0., 100.) / 100.;
    rustycast_cues::Profile {
        energy: rate(sound),
        rhythm: unit(hits as f32 / (seconds * 10.) + 0.16 * mean(sound, |s| s.attack)),
        bass: unit(0.55 * mean(sound, |s| s.bass).sqrt() + bass as f32 / (seconds * 14.)),
        voice: unit(voice),
        density: unit(mean(sound, |s| s.density)),
        level: unit(intensity(sound)),
        movement: ((intensity(right) - intensity(left)) * 100.).round() / 100.,
    }
}

/// A larger step from one song to the next is a break.
const STEP: f32 = 2.;

impl Energy {
    /// Whether this song begins about as energetic as another one ends.
    pub fn follows(&self, before: &Self) -> bool {
        (before.end - self.start).abs() <= STEP + 1e-3
    }

    /// `None` if there is hardly anything to hear.
    pub fn new(sound: &[Sound]) -> Option<Self> {
        let seconds: Vec<f32> = sound
            .chunks(SECOND)
            .map(|s| s.iter().map(|s| s.power).sum::<f32>() / s.len() as f32)
            .collect();
        // Like the loudness of a programme: long quiet parts do not lower the level of the rest.
        let mean = |floor: f32| {
            let loud = || seconds.iter().filter(|p| **p > floor);
            loud().sum::<f32>() / loud().count().max(1) as f32
        };
        let level = mean(mean(0.) * 0.1);
        let first = seconds.iter().position(|p| *p > level * BEGUN)? * SECOND;
        let last = (seconds.iter().rposition(|p| *p > level * ENDING)? + 1) * SECOND;
        let last = last.min(sound.len()).max(first + 1);
        // Give the body of the song a vote independent of brief drops and long fades.
        let body = &sound[first..last];
        let mut blocks: Vec<_> =
            body.chunks(4 * SECOND).filter(|w| w.len() >= 2 * SECOND).map(rate).collect();
        blocks.sort_by(f32::total_cmp);
        let all = rate(body);
        let typical = blocks.get(blocks.len() * 3 / 5).copied().unwrap_or(all);
        Some(Self {
            whole: ((0.65 * all + 0.35 * typical) * 10.).round() / 10.,
            start: rate(&sound[first..(first + EDGE).min(last)]),
            end: rate(&sound[last.saturating_sub(EDGE).max(first)..last]),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sustained_bass_is_not_a_drum_pattern() {
        let mut frames =
            vec![
                Sound { density: 0.45, power: 1., bass: 0.25, peak: 2., attack: 1., treble: 0.6 };
                4 * SECOND
            ];
        let steady = rate(&frames);
        frames[0].bass = 0.;
        assert!((rate(&frames) - steady).abs() < 0.2);
        // Identical average bass power, with repeated pulses instead of a drone.
        for (i, frame) in frames.iter_mut().enumerate() {
            frame.bass = if i % 20 < 10 { 0.5 } else { 0. };
        }
        assert!(rate(&frames) > steady + 0.5);
    }
}

#[test]
fn distinguish_a_swell_from_a_fade_and_describe_vocal_and_band_activity() {
    let mut f =
        vec![Sound { density: 0.7, power: 1., bass: 0.2, peak: 2., attack: 0.8, treble: 0.4 }; 200];
    for x in &mut f[..100] {
        x.power = 0.04;
    }
    let up = profile(&f, 0.8);
    f.reverse();
    let down = profile(&f, 0.);
    assert!(up.movement > 0.3 && down.movement < -0.3);
    assert!(up.density > 0.6 && up.voice > down.voice && up.rhythm > 0. && up.bass > 0.);
}
