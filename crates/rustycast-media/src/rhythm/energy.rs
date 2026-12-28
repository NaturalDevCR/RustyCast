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

/// What is measured of a passage: level, attacks and treble.
fn measure(sound: &[Sound], level: f32) -> [f32; 3] {
    let mean = |f: fn(&Sound) -> f32| sound.iter().map(f).sum::<f32>() / sound.len() as f32;
    let (power, treble) = (mean(|s| s.power), mean(|s| s.treble));
    let db = |x: f32| 10. * x.max(1e-6).log10();
    [
        db(power / level).clamp(-30., 6.),
        mean(|s| s.attack),
        db(treble / power.max(1e-9)).clamp(-40., 0.),
    ]
}

/// Provisional.
const BASE: f32 = 6.;
const WEIGHTS: [f32; 3] = [0.12, 0.8, 0.12];

fn rate(sound: &[Sound], level: f32) -> f32 {
    let sum: f32 = measure(sound, level).iter().zip(WEIGHTS).map(|(x, w)| x * w).sum();
    ((BASE + sum).clamp(1., 10.) * 10.).round() / 10.
}

/// A larger step from one song to the next is a break.
const STEP: f32 = 2.5;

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
        Some(Self {
            whole: rate(&sound[first..last], level),
            start: rate(&sound[first..(first + EDGE).min(last)], level),
            end: rate(&sound[last.saturating_sub(EDGE).max(first)..last], level),
        })
    }
}
